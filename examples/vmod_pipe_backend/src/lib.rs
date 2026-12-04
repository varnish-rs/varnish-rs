use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, SystemTime};

use varnish::vcl::{
    Backend, Ctx, HttpHeaders, LogTag, PipeAcct, PipeRequest, PipeStream, StreamClose, VclBackend,
    VclError,
};

varnish::run_vtc_tests!("tests/*.vtc");

/// The VCL object: holds the Rust [`Backend`], whose `pipe()` does the work.
struct Pipe {
    backend: Backend<PipeOrigin, ()>,
}

/// A backend that really pipes: `VclBackend::pipe()` relays a `vcl_pipe` transaction between
/// the client and an origin server, like core does for its own backends (`vbe_dir_http1pipe()`
/// and `V1P_Process()`).
///
/// It only pipes: picking it for anything but `vcl_pipe` fails the fetch.
///
/// ```vcl
/// import pipe_backend;
///
/// sub vcl_init {
///     new ws = pipe_backend.origin("127.0.0.1:8080");
/// }
///
/// sub vcl_recv {
///     if (req.http.upgrade ~ "(?i)websocket") {
///         set req.backend_hint = ws.backend();
///         return (pipe);
///     }
/// }
/// ```
///
/// What `pipe()` does:
/// 1. connect to the origin, waiting at most 3.5s per resolved address (`connect_timeout`'s
///    default). On failure, log an `Error` and end with `TxError`, accounted with `PipeAcct` as
///    for core's backends (tried and failed, not refused),
/// 2. send it `bereq`'s request line and headers (core forces `Connection: close` on them),
/// 3. send it what Varnish already read from the client (`PipeRequest::forward_preamble()`),
/// 4. copy bytes both ways, one thread per direction (the worker thread does one), until both
///    sides closed. When one side closes, the other one gets an EOF (half-close) and may keep
///    talking. A connection reset or a broken pipe, on a read or a write, ends that direction
///    the same way, as core does: a client dropping a WebSocket is not an error. That ends
///    with `TxPipe`.
///
/// The pipe also ends, with `RxTimeout`, when no byte moved in either direction for
/// `pipe_timeout`, or at `pipe_task_deadline`/`bereq.task_deadline`, and with `TxError`, logged
/// as an `Error`, when a read or a write fails otherwise (a write to the origin also fails when
/// it makes no progress for `pipe_timeout`). With neither a `pipe_timeout` nor a deadline,
/// a side that never closes keeps the pipe, and its worker thread, forever, as in core.
/// The deadline has a limit: with `pipe_timeout=0`, a thread blocked in a write to a peer that
/// stopped reading is only stopped by the deadline once that write returns.
#[varnish::vmod(docs = "README.md")]
mod pipe_backend {
    use varnish::ffi::VCL_BACKEND;
    use varnish::vcl::{Backend, Ctx, VclError};

    use super::{resolve, Pipe, PipeOrigin};

    impl Pipe {
        /// Create a backend piping to `addr`: `host:port`, or `host port` like varnishtest's
        /// `${s1_sock}`. The address is resolved once, when the VCL loads.
        pub fn origin(ctx: &mut Ctx, #[vcl_name] name: &str, addr: &str) -> Result<Self, VclError> {
            let addrs = resolve(addr)
                .map_err(|e| VclError::new(format!("pipe_backend.origin(): {addr}: {e}")))?;
            let origin = PipeOrigin {
                addr: addr.to_owned(),
                addrs,
            };
            let backend = Backend::new(ctx, "pipe_backend", name, origin, false)?;
            Ok(Pipe { backend })
        }

        /// The backend, for `req.backend_hint`.
        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }
    }
}

/// Resolves `host:port`, or `host port` (varnishtest's macros, Varnish's `.host`).
fn resolve(addr: &str) -> io::Result<Vec<SocketAddr>> {
    let addrs: Vec<_> = match addr.rsplit_once(' ') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            (host, port).to_socket_addrs()?.collect()
        }
        None => addr.to_socket_addrs()?.collect(),
    };
    if addrs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no address found",
        ));
    }
    Ok(addrs)
}

/// The default of Varnish's `connect_timeout` parameter, which the safe API doesn't expose, so
/// a fixed value is used.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(3500);

struct PipeOrigin {
    /// As given, for logs
    addr: String,
    addrs: Vec<SocketAddr>,
}

impl VclBackend<()> for PipeOrigin {
    fn get_response(&self, _: &mut Ctx) -> Result<Option<()>, VclError> {
        Err("pipe_backend only supports vcl_pipe".into())
    }

    fn pipe(&self, ctx: &mut Ctx, req: &mut PipeRequest<'_>) -> StreamClose {
        match self.relay(ctx, req) {
            Ok(None) => StreamClose::TxPipe,
            Ok(Some(Expired::Idle | Expired::Deadline)) => StreamClose::RxTimeout,
            Err(e) => {
                ctx.log(LogTag::Error, format!("pipe_backend: {e}"));
                StreamClose::TxError
            }
        }
    }
}

impl PipeOrigin {
    /// Tries each address in turn, like `TcpStream::connect()`, but with a timeout.
    fn connect(&self) -> io::Result<TcpStream> {
        let mut error = io::Error::from(io::ErrorKind::NotFound);
        for addr in &self.addrs {
            match TcpStream::connect_timeout(addr, CONNECT_TIMEOUT) {
                Ok(stream) => return Ok(stream),
                Err(e) => error = e,
            }
        }
        Err(error)
    }

    /// The whole pipe: `Ok(None)` if both sides closed, `Ok(Some(_))` if it timed out.
    fn relay(&self, ctx: &Ctx, req: &mut PipeRequest<'_>) -> Result<Option<Expired>, String> {
        // 1. Connect. Returning an error without `req.refuse()` means "tried and failed".
        let pipe_timeout = recv_timeout(req.pipe_timeout());
        let origin = self
            .connect()
            .map_err(|e| format!("cannot connect to {}: {e}", self.addr))?;
        // The client's write timeout is Varnish's `idle_send_timeout`. Without one here, an
        // origin that stops reading would block a write, and the pipe, forever: give up when a
        // write made no progress for `pipe_timeout`.
        origin
            .set_write_timeout(pipe_timeout)
            .map_err(|e| format!("cannot set the origin's write timeout: {e}"))?;

        // 2. The request line and headers, like `V1F_SendReq()`.
        let bereq = ctx.http_bereq.as_ref().ok_or("no bereq")?;
        let head = request_head(bereq);
        (&origin)
            .write_all(&head)
            .map_err(|e| format!("cannot send the request headers: {e}"))?;
        req.acct().add_bereq_hdrbytes(head.len() as u64);

        // 3. The cached body and the bytes read past the headers, which must come first.
        req.forward_preamble(&mut &origin)
            .map_err(|e| format!("cannot send the preamble: {e}"))?;

        // 4. Copy both ways, like `V1P_Process()`, until both sides closed. The `Ctx` stays on
        // this thread: the copy threads only get the sockets and the accounting.
        let clock = Clock {
            pipe_timeout,
            deadline: req.deadline(),
            start: SystemTime::now(),
        };
        let client = req.client();
        let acct = req.acct();
        let stop = OnceLock::new();
        let to_client = Direction {
            src: &origin,
            dst: client,
            dir: "from the origin to the client",
            clock: &clock,
            acct,
            stop: &stop,
        };
        let to_origin = Direction {
            src: client,
            dst: &origin,
            dir: "from the client to the origin",
            clock: &clock,
            acct,
            stop: &stop,
        };
        // Scoped: the thread can't outlive `pipe()`, which must not return before the copy is
        // over anyway, since Varnish closes the client connection right after.
        thread::scope(|s| {
            // `Builder`, unlike `s.spawn()`, doesn't panic if the thread can't start.
            thread::Builder::new().spawn_scoped(s, || {
                to_client.run(|buf| acct.write_out(&mut &*client, buf));
            })?;
            to_origin.run(|buf| acct.write_in(&mut &origin, buf));
            Ok::<_, io::Error>(())
        })
        .map_err(|e| format!("cannot start the copy thread: {e}"))?;
        match stop.into_inner() {
            None => Ok(None),
            Some(Stop::Expired(why)) => Ok(Some(why)),
            Some(Stop::Failed(e)) => Err(e),
        }
    }
}

/// `bereq`'s request line, headers and the empty line ending them.
fn request_head(bereq: &HttpHeaders) -> Vec<u8> {
    let mut head = Vec::with_capacity(1024);
    let line = [bereq.method(), bereq.url(), bereq.proto()];
    for (i, part) in line.iter().enumerate() {
        if i > 0 {
            head.push(b' ');
        }
        head.extend_from_slice(part.as_ref().map_or(&b""[..], AsRef::as_ref));
    }
    head.extend_from_slice(b"\r\n");
    for (name, value) in bereq {
        head.extend_from_slice(name.as_bytes());
        head.extend_from_slice(b": ");
        head.extend_from_slice(value.as_ref());
        head.extend_from_slice(b"\r\n");
    }
    head.extend_from_slice(b"\r\n");
    head
}

/// Core's rule for the client socket's read timeout, applied to the origin's: `pipe_timeout`,
/// 0 meaning none.
fn recv_timeout(pipe_timeout: Duration) -> Option<Duration> {
    (!pipe_timeout.is_zero()).then_some(pipe_timeout)
}

/// Why the pipe ended before both sides closed.
enum Stop {
    Expired(Expired),
    Failed(String),
}

#[derive(Debug, PartialEq)]
enum Expired {
    /// No byte moved in either direction for `pipe_timeout`
    Idle,
    /// The pipe's deadline passed
    Deadline,
}

/// When the pipe must end.
struct Clock {
    pipe_timeout: Option<Duration>,
    deadline: Option<SystemTime>,
    /// When the copy started. Until a byte moves, the pipe is idle since then: what was sent
    /// before (the headers, the preamble) doesn't count.
    start: SystemTime,
}

impl Clock {
    /// How long the next read may wait (`None`: forever), or why the pipe must end now.
    ///
    /// A read timing out only means that its direction was quiet: the pipe is idle only if no
    /// byte moved in either direction (`t_last`, from `PipeAcct`) for `pipe_timeout`. Until
    /// then, the read waits for the rest of that time, so the pipe ends right when it's idle
    /// for `pipe_timeout`, whichever direction notices.
    fn next_wait(
        &self,
        now: SystemTime,
        t_last: Option<SystemTime>,
    ) -> Result<Option<Duration>, Expired> {
        let mut wait = None;
        if let Some(deadline) = self.deadline {
            let left = deadline.duration_since(now).unwrap_or_default();
            if left.is_zero() {
                return Err(Expired::Deadline);
            }
            wait = Some(left);
        }
        if let Some(timeout) = self.pipe_timeout {
            let last = t_last.map_or(self.start, |t| t.max(self.start));
            let quiet = now.duration_since(last).unwrap_or_default();
            let left = timeout.saturating_sub(quiet);
            if left.is_zero() {
                return Err(Expired::Idle);
            }
            wait = Some(wait.map_or(left, |w: Duration| w.min(left)));
        }
        Ok(wait)
    }
}

/// What the copy needs from both connections. `PipeStream` and `TcpStream` both have it, but
/// not through a common trait.
trait Socket: Sync {
    fn recv(&self, buf: &mut [u8]) -> io::Result<usize>;
    fn shutdown(&self, how: Shutdown) -> io::Result<()>;
    fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()>;
}

impl Socket for PipeStream {
    fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut s = self;
        s.read(buf)
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        PipeStream::shutdown(self, how)
    }
    fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
        PipeStream::set_read_timeout(self, dur)
    }
}

impl Socket for TcpStream {
    fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut s = self;
        s.read(buf)
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        TcpStream::shutdown(self, how)
    }
    fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, dur)
    }
}

/// One direction of the pipe.
struct Direction<'a> {
    src: &'a dyn Socket,
    dst: &'a dyn Socket,
    /// For error messages
    dir: &'static str,
    clock: &'a Clock,
    acct: &'a PipeAcct,
    /// Set by the first direction that ends the whole pipe
    stop: &'a OnceLock<Stop>,
}

impl Direction<'_> {
    /// Copies from `src` to `dst`, with `write`, which counts the bytes. Returns when `src`
    /// closes or a peer goes away (after passing the EOF on), or when the pipe ends.
    fn run(&self, write: impl Fn(&[u8]) -> io::Result<()>) {
        // On the heap: the calling worker thread has a small stack.
        let mut buf = vec![0; 64 * 1024];
        if let Err(stop) = self.arm() {
            return self.end(stop);
        }
        loop {
            match self.src.recv(&mut buf) {
                Ok(0) => return self.half_close(),
                Ok(n) => {
                    if let Err(e) = write(&buf[..n]) {
                        if peer_gone(&e) {
                            return self.half_close();
                        }
                        return self.fail("write", &e);
                    }
                    // Only a deadline can expire while bytes move: shorten the read timeout
                    // as it nears.
                    if self.clock.deadline.is_some() {
                        if let Err(stop) = self.arm() {
                            return self.end(stop);
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if timed_out(&e) => {
                    if let Err(stop) = self.arm() {
                        return self.end(stop);
                    }
                }
                Err(e) if peer_gone(&e) => return self.half_close(),
                Err(e) => return self.fail("read", &e),
            }
        }
    }

    /// Ends this direction only: pass the EOF on, the other direction may go on.
    fn half_close(&self) {
        let _ = self.dst.shutdown(Shutdown::Write);
    }

    /// Sets the read timeout for the next read, unless the pipe must end now.
    fn arm(&self) -> Result<(), Stop> {
        let wait = self
            .clock
            .next_wait(SystemTime::now(), self.acct.t_last())
            .map_err(Stop::Expired)?;
        self.src
            .set_read_timeout(wait)
            .map_err(|e| Stop::Failed(format!("cannot set the read timeout {}: {e}", self.dir)))
    }

    fn fail(&self, op: &str, e: &io::Error) {
        self.end(Stop::Failed(format!("{op} failed {}: {e}", self.dir)));
    }

    /// Ends the whole pipe. Shutting both connections down wakes the other direction up, its
    /// read returning EOF (or its write failing): only the first reason is kept.
    fn end(&self, stop: Stop) {
        if self.stop.set(stop).is_ok() {
            let _ = self.src.shutdown(Shutdown::Both);
            let _ = self.dst.shutdown(Shutdown::Both);
        }
    }
}

/// A peer went away: like an EOF, that only ends one direction, as in core's `V1P_Process()`,
/// where a failing read or write ends its direction and the pipe still ends with `TxPipe`.
/// Anything else is an error.
fn peer_gone(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
    )
}

/// A read timeout (`SO_RCVTIMEO`) expired: `EAGAIN`, which `std` reports as `WouldBlock`.
fn timed_out(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::{Duration, SystemTime};

    use super::{peer_gone, recv_timeout, resolve, timed_out, Clock, Expired};

    const S: Duration = Duration::from_secs(1);

    fn clock(pipe_timeout: Option<u32>, deadline: Option<u32>) -> (Clock, SystemTime) {
        let start = SystemTime::UNIX_EPOCH + 1000 * S;
        let clock = Clock {
            pipe_timeout: pipe_timeout.map(|t| t * S),
            deadline: deadline.map(|d| start + d * S),
            start,
        };
        (clock, start)
    }

    #[test]
    fn idle_counts_from_the_copy_start_until_a_byte_moves() {
        let (c, start) = clock(Some(10), None);
        assert_eq!(c.next_wait(start, None), Ok(Some(10 * S)));
        assert_eq!(c.next_wait(start + 4 * S, None), Ok(Some(6 * S)));
        assert_eq!(c.next_wait(start + 10 * S, None), Err(Expired::Idle));
        // Bytes moved before the copy (the preamble) don't make the pipe idle sooner.
        let before = start - 5 * S;
        assert_eq!(c.next_wait(start + 4 * S, Some(before)), Ok(Some(6 * S)));
    }

    #[test]
    fn traffic_either_way_keeps_the_pipe_alive() {
        let (c, start) = clock(Some(10), None);
        // A read timed out after 10s, but bytes moved 3s ago: wait for the 7s left.
        let last = start + 7 * S;
        assert_eq!(c.next_wait(start + 10 * S, Some(last)), Ok(Some(7 * S)));
        assert_eq!(c.next_wait(start + 17 * S, Some(last)), Err(Expired::Idle));
    }

    #[test]
    fn the_deadline_wins_when_nearer() {
        let (c, start) = clock(Some(10), Some(4));
        assert_eq!(c.next_wait(start, None), Ok(Some(4 * S)));
        assert_eq!(c.next_wait(start + 3 * S, Some(start + 3 * S)), Ok(Some(S)));
        // Busy, but past the deadline
        let now = start + 4 * S;
        assert_eq!(c.next_wait(now, Some(now)), Err(Expired::Deadline));
    }

    #[test]
    fn no_limit_waits_forever() {
        let (c, start) = clock(None, None);
        assert_eq!(c.next_wait(start + 1000 * S, None), Ok(None));
        let (c, start) = clock(None, Some(5));
        assert_eq!(c.next_wait(start + 1000 * S, None), Err(Expired::Deadline));
        assert_eq!(recv_timeout(Duration::ZERO), None);
        assert_eq!(recv_timeout(S), Some(S));
    }

    #[test]
    fn a_peer_going_away_is_not_an_error() {
        use io::ErrorKind::*;
        for kind in [ConnectionReset, BrokenPipe] {
            let e = io::Error::from(kind);
            assert!(peer_gone(&e), "{kind:?}");
            assert!(!timed_out(&e), "{kind:?}");
        }
        for kind in [ConnectionAborted, TimedOut, WouldBlock, Other] {
            assert!(!peer_gone(&io::Error::from(kind)), "{kind:?}");
        }
    }

    #[test]
    fn addresses() {
        let colon = resolve("127.0.0.1:80").unwrap();
        assert_eq!(colon, resolve("127.0.0.1 80").unwrap());
        assert_eq!(resolve("::1 80").unwrap(), resolve("[::1]:80").unwrap());
        assert!(resolve("127.0.0.1").is_err());
        assert!(resolve("127.0.0.1 http").is_err());
    }
}

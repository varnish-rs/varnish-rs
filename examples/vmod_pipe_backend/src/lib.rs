use std::io::{self, Read};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::time::{Duration, Instant, SystemTime};

use varnish::vcl::{
    Backend, Ctx, HttpHeaders, LogTag, PipeAcct, PipeRefused, PipeRequest, PipeStream, StreamClose,
    VclBackend, VclError,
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
///    default) and never past the pipe's deadline. On failure, log an `Error` and end with
///    `TxError`, accounted with `PipeAcct` as for core's backends (tried and failed, not
///    refused),
/// 2. send it `bereq`'s request line and headers (core forces `Connection: close` on them),
/// 3. send it what Varnish already read from the client (`PipeRequest::forward_preamble()`),
/// 4. copy bytes both ways until both sides closed, from one thread waiting on both
///    connections with `poll()`, as core does. When one side closes, the other one gets an EOF
///    (half-close) and may keep talking. A connection reset or a broken pipe, on a read or a
///    write, ends that direction the same way, as core does: a client dropping a WebSocket is
///    not an error. That ends with `TxPipe`.
///
/// The pipe also ends, with `RxTimeout`, when no byte moved in either direction for
/// `pipe_timeout`, or at `pipe_task_deadline`/`bereq.task_deadline`, and with `TxError`, logged
/// as an `Error`, when a read or a write fails otherwise. With neither a `pipe_timeout` nor a
/// deadline, a side that never closes keeps the pipe, and its worker thread, forever, as in
/// core.
///
/// Writes block, as in core: nothing else happens while a peer that stopped reading holds one
/// up, not even the deadline. A write to the client gives up after `idle_send_timeout`, and
/// one to the origin after `pipe_timeout` (never if it is 0).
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

    fn pipe(&self, ctx: &mut Ctx, req: &mut PipeRequest<'_>) -> Result<StreamClose, PipeRefused> {
        // Never a refusal: an error here means "tried and failed".
        Ok(match self.relay(ctx, req) {
            Ok(None) => StreamClose::TxPipe,
            Ok(Some(Expired::Idle | Expired::Deadline)) => StreamClose::RxTimeout,
            Err(e) => {
                ctx.log(LogTag::Error, format!("pipe_backend: {e}"));
                StreamClose::TxError
            }
        })
    }
}

impl PipeOrigin {
    /// Tries each address in turn, like `TcpStream::connect()`, but with a timeout, and never
    /// waiting past `deadline`.
    fn connect(&self, deadline: Option<SystemTime>) -> io::Result<TcpStream> {
        let mut error = io::Error::from(io::ErrorKind::NotFound);
        for addr in &self.addrs {
            let timeout = match deadline.map(time_left) {
                Some(left) if left.is_zero() => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the pipe's deadline passed",
                    ))
                }
                Some(left) => left.min(CONNECT_TIMEOUT),
                None => CONNECT_TIMEOUT,
            };
            match TcpStream::connect_timeout(addr, timeout) {
                Ok(stream) => return Ok(stream),
                Err(e) => error = e,
            }
        }
        Err(error)
    }

    /// The whole pipe: `Ok(None)` if both sides closed, `Ok(Some(_))` if it timed out.
    fn relay(&self, ctx: &Ctx, req: &mut PipeRequest<'_>) -> Result<Option<Expired>, String> {
        let pipe_timeout = Some(req.pipe_timeout()).filter(|t| !t.is_zero());
        let deadline = req.deadline();

        // 1. Connect.
        let origin = self
            .connect(deadline)
            .map_err(|e| format!("cannot connect to {}: {e}", self.addr))?;
        // The client's write timeout is Varnish's `idle_send_timeout`. Without one here, an
        // origin that stops reading would block a write, and the pipe, forever: give up when a
        // write made no progress for `pipe_timeout`.
        origin
            .set_write_timeout(pipe_timeout)
            .map_err(|e| format!("cannot set the origin's write timeout: {e}"))?;

        // 2. The request line and headers, like `V1F_SendReq()`.
        let bereq = ctx.http_bereq.as_ref().ok_or("no bereq")?;
        req.acct()
            .write_bereq_hdr(&origin, &request_head(bereq))
            .map_err(|e| format!("cannot send the request headers: {e}"))?;

        // 3. The cached body and the bytes read past the headers, which must come first.
        req.forward_preamble(&origin)
            .map_err(|e| format!("cannot send the preamble: {e}"))?;

        // 4. Copy both ways, like `V1P_Process()`, until both sides closed.
        copy(req.client(), &origin, req.acct(), pipe_timeout, deadline)
    }
}

/// How long until `deadline`, zero if it passed.
fn time_left(deadline: SystemTime) -> Duration {
    deadline
        .duration_since(SystemTime::now())
        .unwrap_or_default()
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

/// Why the pipe ended before both sides closed.
#[derive(Debug, PartialEq)]
enum Expired {
    /// No byte moved in either direction for `pipe_timeout`
    Idle,
    /// The pipe's deadline passed
    Deadline,
}

/// How long `poll()` may wait (`None`: forever), or why the pipe must end now.
///
/// `quiet` is for how long no byte moved, in either direction: one side staying silent doesn't
/// make the pipe idle. It is measured on the monotonic clock, which doesn't follow wall-clock
/// steps. `deadline_left` is what remains until the deadline, a wall-clock time by nature.
fn next_wait(
    pipe_timeout: Option<Duration>,
    quiet: Duration,
    deadline_left: Option<Duration>,
) -> Result<Option<Duration>, Expired> {
    if deadline_left.is_some_and(|left| left.is_zero()) {
        return Err(Expired::Deadline);
    }
    let idle_left = pipe_timeout.map(|timeout| timeout.saturating_sub(quiet));
    if idle_left.is_some_and(|left| left.is_zero()) {
        return Err(Expired::Idle);
    }
    Ok(match (idle_left, deadline_left) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    })
}

/// A `poll()` timeout: milliseconds, rounded up so that the wait is over when `poll()` says
/// so, -1 to wait forever.
fn poll_timeout(wait: Option<Duration>) -> libc::c_int {
    wait.map_or(-1, |w| {
        let ms = w.as_nanos().div_ceil(1_000_000);
        libc::c_int::try_from(ms).unwrap_or(libc::c_int::MAX)
    })
}

/// What one read from a side that `poll()` reported did.
enum Pumped {
    /// Bytes went through
    Moved,
    /// Nothing to read after all
    Nothing,
    /// EOF, or the peer is gone: this direction is over
    Closed,
}

/// Reads once from `src` and writes what came with `write`, which counts the bytes.
fn pump(
    mut src: impl Read,
    buf: &mut [u8],
    write: impl FnOnce(&[u8]) -> io::Result<()>,
) -> Result<Pumped, String> {
    match src.read(buf) {
        Ok(0) => Ok(Pumped::Closed),
        Ok(n) => match write(&buf[..n]) {
            Ok(()) => Ok(Pumped::Moved),
            Err(e) if peer_gone(&e) => Ok(Pumped::Closed),
            Err(e) => Err(format!("write failed: {e}")),
        },
        Err(e) if peer_gone(&e) => Ok(Pumped::Closed),
        Err(e) if retry(&e) => Ok(Pumped::Nothing),
        Err(e) => Err(format!("read failed: {e}")),
    }
}

/// The two-way copy, like `V1P_Process()`: wait for either side with `poll()`, move what it
/// sent to the other side, pass EOFs on, until both directions are over.
fn copy(
    client: &PipeStream,
    origin: &TcpStream,
    acct: &PipeAcct,
    pipe_timeout: Option<Duration>,
    deadline: Option<SystemTime>,
) -> Result<Option<Expired>, String> {
    // On the heap: the worker thread has a small stack.
    let mut buf = vec![0; 64 * 1024];
    let poll_in = |fd: BorrowedFd<'_>| libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [poll_in(client.as_fd()), poll_in(origin.as_fd())];
    // What was sent before (the headers, the preamble) doesn't count: idle since now.
    let mut last_moved = Instant::now();
    // `poll()` ignores negative fds: that is how a direction that ended is left out.
    while fds.iter().any(|fd| fd.fd >= 0) {
        let wait = match next_wait(pipe_timeout, last_moved.elapsed(), deadline.map(time_left)) {
            Ok(wait) => wait,
            Err(why) => return Ok(Some(why)),
        };
        // SAFETY: `fds` is a valid array of 2 `pollfd`, and both sockets outlive the call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, poll_timeout(wait)) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("poll failed: {e}"));
        }
        // Anything reported (data, EOF, an error) shows in the read that follows.
        if fds[0].revents != 0 {
            match pump(client, &mut buf, |b| acct.write_in(origin, b))
                .map_err(|e| format!("from the client to the origin: {e}"))?
            {
                Pumped::Moved => last_moved = Instant::now(),
                Pumped::Nothing => {}
                Pumped::Closed => {
                    // Pass the EOF on: the origin may still have things to say.
                    let _ = origin.shutdown(Shutdown::Write);
                    fds[0].fd = -1;
                }
            }
        }
        if fds[1].revents != 0 {
            match pump(origin, &mut buf, |b| acct.write_out(client, b))
                .map_err(|e| format!("from the origin to the client: {e}"))?
            {
                Pumped::Moved => last_moved = Instant::now(),
                Pumped::Nothing => {}
                Pumped::Closed => {
                    let _ = client.shutdown(Shutdown::Write);
                    fds[1].fd = -1;
                }
            }
        }
    }
    Ok(None)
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

/// Nothing to read after all: go back to `poll()`.
fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::Duration;

    use super::{next_wait, peer_gone, poll_timeout, pump, resolve, retry, Expired, Pumped};

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn idle_counts_the_time_without_traffic_either_way() {
        assert_eq!(
            next_wait(Some(10 * S), Duration::ZERO, None),
            Ok(Some(10 * S))
        );
        assert_eq!(next_wait(Some(10 * S), 4 * S, None), Ok(Some(6 * S)));
        assert_eq!(next_wait(Some(10 * S), 10 * S, None), Err(Expired::Idle));
        assert_eq!(next_wait(Some(10 * S), 17 * S, None), Err(Expired::Idle));
    }

    #[test]
    fn the_deadline_wins_when_nearer() {
        assert_eq!(
            next_wait(Some(10 * S), Duration::ZERO, Some(4 * S)),
            Ok(Some(4 * S))
        );
        assert_eq!(next_wait(Some(10 * S), 8 * S, Some(4 * S)), Ok(Some(2 * S)));
        // Busy, but past the deadline
        let passed = Some(Duration::ZERO);
        assert_eq!(
            next_wait(Some(10 * S), Duration::ZERO, passed),
            Err(Expired::Deadline)
        );
    }

    #[test]
    fn no_limit_waits_forever() {
        assert_eq!(next_wait(None, 1000 * S, None), Ok(None));
        assert_eq!(next_wait(None, 1000 * S, Some(5 * S)), Ok(Some(5 * S)));
        assert_eq!(
            next_wait(None, Duration::ZERO, Some(Duration::ZERO)),
            Err(Expired::Deadline)
        );
        assert_eq!(poll_timeout(None), -1);
    }

    #[test]
    fn poll_timeouts_round_up() {
        assert_eq!(poll_timeout(Some(S)), 1000);
        assert_eq!(poll_timeout(Some(Duration::from_micros(1))), 1);
        assert_eq!(poll_timeout(Some(Duration::from_micros(1001))), 2);
        assert_eq!(poll_timeout(Some(Duration::MAX)), i32::MAX);
    }

    #[test]
    fn a_peer_going_away_is_not_an_error() {
        use io::ErrorKind::*;
        for kind in [ConnectionReset, BrokenPipe] {
            let e = io::Error::from(kind);
            assert!(peer_gone(&e), "{kind:?}");
            assert!(!retry(&e), "{kind:?}");
        }
        for kind in [ConnectionAborted, TimedOut, WouldBlock, Other] {
            assert!(!peer_gone(&io::Error::from(kind)), "{kind:?}");
        }
    }

    #[test]
    fn pump_moves_one_read() {
        let mut buf = [0; 4];
        let mut out = Vec::new();
        let moved = pump(&b"abcdef"[..], &mut buf, |b| {
            out.extend_from_slice(b);
            Ok(())
        });
        assert!(matches!(moved, Ok(Pumped::Moved)));
        assert_eq!(out, b"abcd");
        // EOF, and a peer gone on the write, both end the direction
        assert!(matches!(
            pump(&b""[..], &mut buf, |_| Ok(())),
            Ok(Pumped::Closed)
        ));
        let gone = |_: &[u8]| Err(io::ErrorKind::BrokenPipe.into());
        assert!(matches!(
            pump(&b"x"[..], &mut buf, gone),
            Ok(Pumped::Closed)
        ));
        // Any other write error is one
        let full = |_: &[u8]| Err(io::ErrorKind::WouldBlock.into());
        assert!(pump(&b"x"[..], &mut buf, full).is_err());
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

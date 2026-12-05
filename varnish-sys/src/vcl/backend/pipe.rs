//! What [`VclBackend::pipe`](crate::vcl::VclBackend::pipe) gets to work with: the client
//! connection, the bytes Varnish already consumed from it, and the byte accounting `wrap_pipe`
//! logs once `pipe()` returns.
use std::ffi::CStr;
use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::net::{Shutdown, TcpStream};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fmt, ptr};

use crate::ffi;
use crate::vcl::ctx::cached_req_body_chunks;
use crate::vcl::VclError;

/// Byte accounting for one pipe transaction, logged as the `PipeAcct` record once
/// [`VclBackend::pipe`](crate::vcl::VclBackend::pipe) returns.
///
/// It uses atomics, so threads copying data can update it through a shared reference (see
/// [`PipeRequest::acct`]). As in core's `PipeAcct` record, "in" is client to backend and "out" is
/// backend to client.
#[derive(Debug)]
pub struct PipeAcct {
    bereq_hdr: AtomicU64,
    in_: AtomicU64,
    out: AtomicU64,
    /// `f64::to_bits` of the first movement's time (`VTIM_real()`'s clock, for the `Pipe`
    /// timestamp), 0 if none yet.
    t_first: AtomicU64,
    /// What `last` counts from. Monotonic: idle detection must not follow wall-clock steps.
    base: Instant,
    /// Nanoseconds from `base` to the last time bytes moved, plus one; 0 if they never did.
    last: AtomicU64,
}

impl Default for PipeAcct {
    fn default() -> Self {
        Self {
            bereq_hdr: AtomicU64::new(0),
            in_: AtomicU64::new(0),
            out: AtomicU64::new(0),
            t_first: AtomicU64::new(0),
            base: Instant::now(),
            last: AtomicU64::new(0),
        }
    }
}

impl PipeAcct {
    /// Count `n` bytes of backend request headers (the `bereq` field of `PipeAcct`). Like the
    /// other `add_*` methods, it does nothing when `n` is 0.
    pub fn add_bereq_hdrbytes(&self, n: u64) {
        if n > 0 {
            self.bereq_hdr.fetch_add(n, Ordering::Relaxed);
            self.mark_first(now());
        }
    }

    /// Count `n` bytes moved from the client to the backend.
    pub fn add_in(&self, n: u64) {
        if n > 0 {
            self.in_.fetch_add(n, Ordering::Relaxed);
            self.touch();
        }
    }

    /// Count `n` bytes moved from the backend to the client.
    pub fn add_out(&self, n: u64) {
        if n > 0 {
            self.out.fetch_add(n, Ordering::Relaxed);
            self.touch();
        }
    }

    /// Writes all of `buf`, the backend request headers, to `backend`, like `write_all()`,
    /// counting each successful `write()` with
    /// [`add_bereq_hdrbytes`](Self::add_bereq_hdrbytes). On error, the bytes written before it
    /// stay counted.
    pub fn write_bereq_hdr<W: Write>(&self, backend: W, buf: &[u8]) -> io::Result<()> {
        write_counted(backend, buf, |n| self.add_bereq_hdrbytes(n))
    }

    /// Writes all of `buf` to `backend`, like `write_all()`, counting each successful `write()`
    /// with [`add_in`](Self::add_in). On error, the bytes written before it stay counted.
    ///
    /// `backend` is any [`Write`], taken by value: pass `&stream` for a `TcpStream` or a
    /// `UnixStream`, `&mut writer` otherwise.
    pub fn write_in<W: Write>(&self, backend: W, buf: &[u8]) -> io::Result<()> {
        write_counted(backend, buf, |n| self.add_in(n))
    }

    /// Writes all of `buf` to `client`, like `write_all()`, counting each successful `write()`
    /// with [`add_out`](Self::add_out). On error, the bytes written before it stay counted.
    ///
    /// `client` is any [`Write`], taken by value: [`PipeRequest::client`] as is.
    pub fn write_out<W: Write>(&self, client: W, buf: &[u8]) -> io::Result<()> {
        write_counted(client, buf, |n| self.add_out(n))
    }

    /// Backend request header bytes counted so far.
    pub fn bereq_hdrbytes(&self) -> u64 {
        self.bereq_hdr.load(Ordering::Relaxed)
    }

    /// Client-to-backend bytes counted so far.
    pub fn in_bytes(&self) -> u64 {
        self.in_.load(Ordering::Relaxed)
    }

    /// Backend-to-client bytes counted so far.
    pub fn out_bytes(&self) -> u64 {
        self.out.load(Ordering::Relaxed)
    }

    /// When bytes last moved (`add_in`/`add_out`, or the `write_*` helpers), or `None` if they
    /// never did. On the monotonic clock, so it is safe for idle detection, see the "Timeouts"
    /// section of [`PipeStream`].
    pub fn t_last(&self) -> Option<Instant> {
        match self.last.load(Ordering::Relaxed) {
            0 => None,
            n => Some(self.base + Duration::from_nanos(n - 1)),
        }
    }

    fn touch(&self) {
        self.mark_first(now());
        let nanos = u64::try_from(self.base.elapsed().as_nanos()).unwrap_or(u64::MAX - 1);
        self.last.fetch_max(nanos + 1, Ordering::Relaxed);
    }

    fn mark_first(&self, now: f64) {
        // Only the first caller wins, later ones see a non-zero value.
        let _ =
            self.t_first
                .compare_exchange(0, now.to_bits(), Ordering::Relaxed, Ordering::Relaxed);
    }
}

fn load_time(a: &AtomicU64) -> Option<f64> {
    match a.load(Ordering::Relaxed) {
        0 => None,
        bits => Some(f64::from_bits(bits)),
    }
}

/// Same clock as `VTIM_real()`, in seconds since the epoch, for what ends up in the log.
/// Callable from any thread.
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn to_system_time(secs: f64) -> SystemTime {
    UNIX_EPOCH + Duration::try_from_secs_f64(secs).unwrap_or_default()
}

/// The client connection of a `vcl_pipe` transaction, from [`PipeRequest::client`]
///
/// Like for `&TcpStream`, [`Read`] and [`Write`] are implemented for `&PipeStream`, so
/// `req.client().write_all(...)` works, and threads can share it, one reading and one writing.
/// With a `client: &PipeStream` in a variable, call them through a mutable copy of the
/// reference (`let mut c = client; c.read(&mut buf)`) or pass `client` itself where a `Read` or
/// `Write` is taken by value, as [`PipeAcct::write_out`] does.
/// It doesn't claim to be TCP: the connection can be TCP or a Unix domain socket, depending on
/// the listener the client came through. It adds a few socket helpers
/// ([`shutdown`](Self::shutdown), timeouts, [`set_nonblocking`](Self::set_nonblocking)), and
/// [`AsFd`] reaches the descriptor for anything more specific.
///
/// Varnish owns the descriptor and closes it once `pipe()` returns, so a `PipeStream` never
/// closes it. A backend only ever sees it behind a shared reference and has no way to build
/// one, so it can't keep it or swap it for a stream that would close the descriptor. Shutting
/// it down or changing its timeouts is fine.
///
/// # Limits
///
/// This is the raw session socket, as Varnish left it:
///
/// - **Timeouts**: when `pipe()` starts, the read timeout (`SO_RCVTIMEO`) is
///   [`pipe_timeout`](PipeRequest::pipe_timeout) (none if it is 0), like in core's own pipe; the
///   write timeout is still Varnish's `idle_send_timeout`. A `read()` with nothing to read for
///   that long fails with [`io::ErrorKind::WouldBlock`] (or `TimedOut`). That only means this
///   direction was quiet: the pipe is idle only if the other one was too, so check
///   [`PipeAcct::t_last`] before giving up. Change the timeouts with
///   [`set_read_timeout`](Self::set_read_timeout) and
///   [`set_write_timeout`](Self::set_write_timeout). [`PipeRequest::deadline`] gives you the
///   pipe's overall deadline, but enforcing it is up to you.
/// - **Bytes already read**: whatever Varnish read from the client along with the request
///   headers (the start of a body, pipelined data) sits in Varnish's buffers, and won't come out
///   of this stream. Get them with [`PipeRequest::take_pipelined`] or
///   [`PipeRequest::forward_preamble`].
/// - **TLS**: the stream is never handed out for a TLS client session, whose socket carries
///   ciphertext: such pipes are refused before `pipe()` is called.
/// - **Accounting**: bytes read or written here are only accounted if you count them, see
///   [`PipeAcct`].
pub struct PipeStream {
    // Only used for its `Read` and `Write`, which are plain `recv()`/`send()` (with
    // `MSG_NOSIGNAL`) and work on any stream socket. Never dropped: we don't own the fd.
    stream: ManuallyDrop<TcpStream>,
}

impl PipeStream {
    /// # Safety
    ///
    /// `fd` must be an open stream socket, staying open for as long as the `PipeStream` lives.
    pub(super) unsafe fn from_raw_fd(fd: RawFd) -> Self {
        Self {
            stream: ManuallyDrop::new(TcpStream::from_raw_fd(fd)),
        }
    }

    /// Duplicate the connection into a descriptor of your own.
    ///
    /// The duplicate is yours to close, and it keeps the connection open until dropped, even
    /// after Varnish closed its own descriptor. Convert it with `TcpStream::from()` or
    /// `UnixStream::from()`, depending on the listener.
    ///
    /// Using the duplicate after `pipe()` returned takes the connection out of Varnish's hands,
    /// which has consequences:
    ///
    /// - For Varnish, the session ended when `pipe()` returned: it is logged and counted as
    ///   closed with the [`StreamClose`](crate::vcl::StreamClose) you returned, and it no longer counts against any
    ///   session or thread limit. Nothing sent or received afterwards is logged or accounted.
    /// - The duplicate shares its socket options with the original, including the timeouts
    ///   described in [`PipeStream`].
    /// - Whatever uses the duplicate (a thread, a task) must be done before the VMOD is
    ///   unloaded, which can happen once the VCL is discarded. A thread still running VMOD code
    ///   at that point crashes Varnish. Stop and join such work before then, when the backend is
    ///   dropped at the latest.
    pub fn try_clone_to_owned(&self) -> io::Result<OwnedFd> {
        self.as_fd().try_clone_to_owned()
    }

    /// Shut down the read half, the write half, or both, of the connection.
    ///
    /// Shutting down the write half is how to tell the client that no more data is coming while
    /// still reading what it sends. The descriptor stays open, Varnish closes it.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.stream.shutdown(how)
    }

    /// Set the receive timeout (`SO_RCVTIMEO`), `None` for no timeout. See [`PipeStream`].
    pub fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
        self.stream.set_read_timeout(dur)
    }

    /// Set the send timeout (`SO_SNDTIMEO`), `None` for no timeout.
    pub fn set_write_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
        self.stream.set_write_timeout(dur)
    }

    /// The current receive timeout (`SO_RCVTIMEO`), `None` if there is none.
    pub fn read_timeout(&self) -> io::Result<Option<Duration>> {
        self.stream.read_timeout()
    }

    /// Move the socket in or out of non-blocking mode.
    ///
    /// This is a flag of the open file description, so it also applies to Varnish's descriptor
    /// and to any duplicate made with [`try_clone_to_owned`](Self::try_clone_to_owned). Varnish
    /// only closes its descriptor once `pipe()` returns, so there is nothing to restore for its
    /// sake.
    pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.stream.set_nonblocking(nonblocking)
    }
}

impl fmt::Debug for PipeStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PipeStream")
            .field("fd", &self.as_fd().as_raw_fd())
            .finish()
    }
}

/// The receive timeout to give the client socket when `pipe()` starts: core's pipe waits
/// `pipe_timeout` for data, and 0 means no timeout (a zero `SO_RCVTIMEO` does too, but
/// `std` refuses a zero `Duration`).
pub(super) fn recv_timeout(pipe_timeout: Duration) -> Option<Duration> {
    (!pipe_timeout.is_zero()).then_some(pipe_timeout)
}

impl Read for &PipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.stream).read(buf)
    }

    fn read_vectored(&mut self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        (&*self.stream).read_vectored(bufs)
    }
}

impl Write for &PipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.stream).write(buf)
    }

    fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        (&*self.stream).write_vectored(bufs)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsFd for PipeStream {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

/// What [`VclBackend::pipe`](crate::vcl::VclBackend::pipe) returns to decline a pipe.
///
/// The request is then accounted as if never piped (`ReqAcct` instead of `PipeAcct`), and the
/// transaction ends with [`StreamClose::TxError`](crate::vcl::StreamClose::TxError), like with a director that can't pipe.
///
/// Only do it before the pipe started (see [`PipeRequest`]): once data moved, the pipe is
/// accounted with `PipeAcct` anyway, the refusal is logged as an `Error`, and the transaction
/// still ends with [`StreamClose::TxError`](crate::vcl::StreamClose::TxError).
///
/// Returning `Ok(StreamClose::TxError)` instead means "tried and failed": the pipe is accounted
/// with [`PipeAcct`], like core does when it fails to connect to its backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipeRefused;

/// The client side of a `vcl_pipe` transaction, handed to
/// [`VclBackend::pipe`](crate::vcl::VclBackend::pipe).
///
/// The pipe "starts" with the first data movement: the first call to
/// [`take_pipelined`](Self::take_pipelined) or [`forward_preamble`](Self::forward_preamble), or
/// the first [`PipeAcct`] `add_*` call counting at least a byte, whichever comes first. [`client`](Self::client) never
/// does, so the client socket can be set up before connecting to the backend.
///
/// The `Pipe` timestamp is that first time, also returned by [`started`](Self::started). It is
/// logged with `PipeSess` and the `PipeAcct` record once `pipe()` returns, like core does for its
/// own backends. A `pipe()` that returns without starting (say, because the backend connection
/// failed) logs no timestamps. Core stamps `Pipe` after sending the cached body, here it is
/// before.
///
/// Not `Send` or `Sync`: it points at the request, which only the calling worker thread may
/// touch. Threads spawned by `pipe()` may use the `&PipeStream` from [`client`](Self::client) and
/// the `&PipeAcct` from [`acct`](Self::acct), but never the `Ctx` (including `ctx.log()`).
///
/// ```compile_fail,E0277
/// # mod varnish { pub use varnish_sys::vcl; }
/// fn is_send<T: Send>() {}
/// is_send::<varnish::vcl::PipeRequest<'static>>();
/// ```
///
/// ```compile_fail,E0277
/// # mod varnish { pub use varnish_sys::vcl; }
/// fn is_sync<T: Sync>() {}
/// is_sync::<varnish::vcl::PipeRequest<'static>>();
/// ```
#[derive(Debug)]
pub struct PipeRequest<'a> {
    req: *mut ffi::req,
    bo: *mut ffi::busyobj,
    client: PipeStream,
    acct: PipeAcct,
    preamble_sent: bool,
    _req: PhantomData<&'a mut ffi::req>,
}

impl<'a> PipeRequest<'a> {
    /// SAFETY: `req` and `bo` must be valid for `'a`, and `fd` must be the client socket of `req`,
    /// owned by its session.
    pub(super) unsafe fn new(req: *mut ffi::req, bo: *mut ffi::busyobj, fd: RawFd) -> Self {
        Self {
            req,
            bo,
            // Never closes the fd: `cnt_pipe` does (`SES_Close`) after `.http1pipe` returns.
            client: PipeStream::from_raw_fd(fd),
            acct: PipeAcct::default(),
            preamble_sent: false,
            _req: PhantomData,
        }
    }

    /// The client connection. Using it never starts the pipe (see [`PipeRequest`]).
    ///
    /// See [`PipeStream`] for what it is and isn't. In short: don't expect TCP, mind Varnish's
    /// socket timeouts, and Varnish closes it after `pipe()` returns.
    pub fn client(&self) -> &PipeStream {
        &self.client
    }

    /// Bytes the client sent after the request headers that Varnish already read from the socket:
    /// the start of a request body, a WebSocket's first frame, pipelined requests... They must
    /// reach the backend before anything else read from [`client`](Self::client). Starts the
    /// pipe.
    ///
    /// Returns them once, like core: later calls return `None`. Count them with
    /// [`PipeAcct::add_in`] once forwarded (or use [`forward_preamble`](Self::forward_preamble),
    /// which does both).
    #[must_use = "these bytes are handed out once: dropping them loses client data"]
    pub fn take_pipelined(&mut self) -> Option<&'a [u8]> {
        self.acct.mark_first(now());
        // SAFETY: `req` is valid for `'a` (see `new`), and so is its `htc` while a client request
        // is processed.
        unsafe { take_pipelined(self.req) }
    }

    /// The request body, if VCL cached it (`std.cache_req_body()`), as a list of chunks, or
    /// `None` if it didn't. `Err` only if iterating over the cached chunks fails.
    ///
    /// Without caching, the body is still on the client connection (or in
    /// [`take_pipelined`](Self::take_pipelined)), and gets piped like any other byte.
    pub fn cached_body(&self) -> Result<Option<Vec<&'a [u8]>>, VclError> {
        // SAFETY: `req` is valid for `'a`.
        let cached = unsafe { (*self.req).req_body_status } == unsafe { ffi::BS_CACHED.as_ptr() };
        if !cached {
            return Ok(None);
        }
        // SAFETY: `req` is valid for `'a`.
        unsafe { cached_req_body_chunks(self.req) }.map(Some)
    }

    /// Writes to `origin` (the backend connection, after sending it the request headers) what
    /// Varnish already consumed from the client, like core does: the cached body if any, then the
    /// pipelined bytes. Starts the pipe.
    ///
    /// The cached body is counted as "out" and the pipelined bytes as "in". Counting the body as
    /// "out" (backend to client) looks wrong, but it is what core does for its own backends, so
    /// the `PipeAcct` records match.
    ///
    /// `origin` is any [`Write`], taken by value: `&stream` for a `TcpStream` or a `UnixStream`.
    ///
    /// Call it once, right after sending the request headers: any later call, after success or
    /// failure, returns an error without writing anything. An error is fatal for the pipe, as in
    /// core. The bytes written before it are still counted, as core does for the request body.
    pub fn forward_preamble<W: Write>(&mut self, origin: W) -> io::Result<()> {
        self.claim_preamble()?;
        self.acct.mark_first(now());
        // A failed iteration must not go unnoticed: the backend would wait for a body that never
        // comes.
        let chunks = self
            .cached_body()
            .map_err(|e| io::Error::other(e.to_string()))?
            .unwrap_or_default();
        let req = self.req;
        // SAFETY: `req` is valid for `'a`, and so is its `htc`.
        forward(
            origin,
            &chunks,
            || unsafe { take_pipelined(req) },
            &self.acct,
        )
    }

    /// Marks the preamble as sent, failing if it already was. Separate from `forward_preamble()`
    /// so that the single-use rule can be tested without a live `req`. A failed
    /// `forward_preamble()` still consumes the claim: it may have written part of the preamble.
    fn claim_preamble(&mut self) -> io::Result<()> {
        if std::mem::replace(&mut self.preamble_sent, true) {
            return Err(io::Error::other("forward_preamble() already called"));
        }
        Ok(())
    }

    /// The accounting logged when `pipe()` returns.
    pub fn acct(&self) -> &PipeAcct {
        &self.acct
    }

    /// How long the pipe may stay idle (`pipe_timeout` parameter), `Duration::ZERO` meaning no
    /// timeout. Core's own backends close the pipe after that long without traffic in either
    /// direction.
    // A method, not an associated function: it's a property of this pipe, even if Varnish only
    // has a global value for now.
    #[allow(clippy::unused_self)]
    pub fn pipe_timeout(&self) -> Duration {
        // SAFETY: `cache_param` is set for the whole lifetime of the child process.
        let secs = unsafe { (*ffi::cache_param).pipe_timeout.0 };
        Duration::try_from_secs_f64(secs).unwrap_or(Duration::ZERO)
    }

    /// When the whole pipe transaction must end, if ever: `bereq.task_deadline` if set, otherwise
    /// the `pipe_task_deadline` parameter, counted from when the session last went idle (before
    /// this request), as core does for its own backends.
    pub fn deadline(&self) -> Option<SystemTime> {
        // SAFETY: `req`, `req->sp` and `bo` are valid for `'a`; `cache_param` is always set.
        let (task_deadline, t_idle) = unsafe {
            let mut d = (*self.bo).task_deadline.0;
            if d.is_nan() {
                d = (*ffi::cache_param).pipe_task_deadline.0;
            }
            (d, (*(*self.req).sp).t_idle.0)
        };
        (task_deadline > 0.0).then(|| to_system_time(t_idle + task_deadline))
    }

    /// Whether the pipe started, and when: its `Pipe` timestamp (see [`PipeRequest`]).
    ///
    /// That is the time of the first data movement: `take_pipelined()`, `forward_preamble()` or
    /// any [`PipeAcct`] `add_*`/`write_*` call counting at least a byte, whichever came first.
    pub fn started(&self) -> Option<SystemTime> {
        load_time(&self.acct.t_first).map(to_system_time)
    }

    /// Logs what core's own backends log at the end of a pipe: the `Pipe` and `PipeSess`
    /// timestamps and `PipeAcct`, unless the pipe was refused before starting: `refused` is
    /// whether `pipe()` returned [`PipeRefused`].
    ///
    /// SAFETY: must only be called once, from `wrap_pipe`, after `pipe()` returned.
    pub(super) unsafe fn finish(&self, req_hdrbytes: u64, refused: bool) {
        let req = self.req;
        match (load_time(&self.acct.t_first), refused) {
            (None, true) => {
                // Like a director without `.http1pipe`: the request was never piped.
                (*req).acct.req_hdrbytes += req_hdrbytes;
                return;
            }
            (None, false) => {}
            (Some(t), refused) => {
                ts_req(req, c"Pipe", t);
                if refused {
                    ffi::VSLbt(
                        (*req).vsl.as_mut_ptr(),
                        ffi::VslTag::Error,
                        ffi::txt::from_str("pipe: refused after it started, accounted as piped"),
                    );
                }
                ts_req(req, c"PipeSess", now());
            }
        }
        // Like core's backends: the request header bytes go to `PipeAcct`, so core must not log
        // `ReqAcct` as well.
        (*req).set_res_pipe(1);
        // Same format as core's `V1P_Charge()`.
        let msg = format!(
            "{} {} {} {}",
            req_hdrbytes,
            self.acct.bereq_hdrbytes(),
            self.acct.in_bytes(),
            self.acct.out_bytes()
        );
        ffi::VSLbt(
            (*req).vsl.as_mut_ptr(),
            ffi::VslTag::PipeAcct,
            ffi::txt::from_str(&msg),
        );
    }
}

/// [`PipeRequest::take_pipelined`], without starting the pipe.
///
/// SAFETY: `req` must be valid for `'b`, and so must its `htc` (if set).
unsafe fn take_pipelined<'b>(req: *mut ffi::req) -> Option<&'b [u8]> {
    let htc = (*req).htc;
    if htc.is_null() || (*htc).pipeline_b.is_null() {
        return None;
    }
    let b = (*htc).pipeline_b;
    let e = (*htc).pipeline_e;
    (*htc).pipeline_b = ptr::null_mut();
    (*htc).pipeline_e = ptr::null_mut();
    let len = usize::try_from(e.offset_from(b)).ok()?;
    // `b..e` lies in `req->ws`, which core only resets after `.http1pipe` returns, and `'b` can't
    // outlive `pipe()`.
    Some(std::slice::from_raw_parts(b.cast::<u8>(), len))
}

/// [`PipeRequest::forward_preamble`] once its inputs are known: writes `body` (counted as "out"),
/// then, if that worked, what `pipelined` returns (counted as "in"). The pipelined bytes are only
/// taken once the body was sent, so a failed body write leaves them in place.
fn forward<'b, W: Write>(
    mut origin: W,
    body: &[&[u8]],
    pipelined: impl FnOnce() -> Option<&'b [u8]>,
    acct: &PipeAcct,
) -> io::Result<()> {
    for chunk in body {
        // "out", like core, see `PipeRequest::forward_preamble`.
        acct.write_out(&mut origin, chunk)?;
    }
    if let Some(bytes) = pipelined() {
        acct.write_in(&mut origin, bytes)?;
    }
    Ok(())
}

/// `write_all()`, but passes each successful `write()` length to `count`, so bytes sent before an
/// error are still counted, like core does (`V1F_SendReq()` and `rdf_rw()` count what `write()`
/// returned, even on a later failure).
fn write_counted<W: Write>(mut w: W, mut buf: &[u8], count: impl Fn(u64)) -> io::Result<()> {
    while !buf.is_empty() {
        match w.write(buf) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                count(n as u64);
                buf = &buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// `VSLb_ts_req()`, which is a `static inline` in Varnish 9.0's `cache.h`, so not bindable there.
///
/// SAFETY: `req` must be valid.
unsafe fn ts_req(req: *mut ffi::req, event: &CStr, now: f64) {
    let r = &mut *req;
    if r.t_first.0.is_nan() || r.t_first.0 == 0.0 {
        r.t_first = ffi::vtim_real(now);
        r.t_prev = ffi::vtim_real(now);
    }
    ffi::VSLb_ts(
        r.vsl.as_mut_ptr(),
        event.as_ptr(),
        r.t_first,
        &raw mut r.t_prev,
        ffi::vtim_real(now),
    );
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read, Write};
    use std::net::TcpListener;
    use std::os::fd::AsRawFd;
    use std::time::Duration;

    use super::{forward, recv_timeout, write_counted, PipeAcct, PipeRequest, PipeStream};
    use crate::ffi;

    #[test]
    fn preamble_can_only_be_claimed_once() {
        let mut req: Box<ffi::req> = Box::new(unsafe { std::mem::zeroed() });
        let sock = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut preq =
            unsafe { PipeRequest::new(&raw mut *req, std::ptr::null_mut(), sock.as_raw_fd()) };
        preq.claim_preamble().unwrap();
        let err = preq.claim_preamble().unwrap_err();
        assert_eq!(err.to_string(), "forward_preamble() already called");
    }

    #[test]
    fn recv_timeout_zero_means_none() {
        assert_eq!(recv_timeout(Duration::ZERO), None);
        assert_eq!(
            recv_timeout(Duration::from_secs(60)),
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn stream_helpers_work_on_unix_sockets() {
        let (a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        // SAFETY: `a` outlives `s` and keeps owning the fd.
        let s = unsafe { PipeStream::from_raw_fd(a.as_raw_fd()) };
        s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        assert_eq!(s.read_timeout().unwrap(), Some(Duration::from_millis(20)));
        s.shutdown(std::net::Shutdown::Write).unwrap();
        let mut buf = [0; 1];
        assert_eq!(b.read(&mut buf).unwrap(), 0); // peer sees EOF
        assert!(format!("{s:?}").starts_with("PipeStream"));
        assert!(!format!("{s:?}").contains("TcpStream"));
    }

    /// Accepts `budget` bytes, at most `chunk` per `write()` (after one `Interrupted`), then
    /// fails.
    struct Flaky {
        budget: usize,
        chunk: usize,
        interrupted: bool,
        written: Vec<u8>,
    }

    impl Write for Flaky {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.budget == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = buf.len().min(self.budget).min(self.chunk);
            self.budget -= n;
            self.written.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn flaky(budget: usize) -> Flaky {
        Flaky {
            budget,
            chunk: 3,
            interrupted: false,
            written: Vec::new(),
        }
    }

    #[test]
    fn partial_write_is_counted() {
        let acct = PipeAcct::default();
        let mut w = flaky(7);
        let err = write_counted(&mut w, b"0123456789", |n| acct.add_in(n)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(acct.in_bytes(), 7);
        assert_eq!(w.written, b"0123456");
    }

    #[test]
    fn full_write_is_counted() {
        let acct = PipeAcct::default();
        let mut w = flaky(100);
        write_counted(&mut w, b"0123456789", |n| acct.add_in(n)).unwrap();
        assert_eq!(acct.in_bytes(), 10);
        assert_eq!(w.written, b"0123456789");
    }

    #[test]
    fn write_zero_is_an_error() {
        struct Zero;
        impl Write for Zero {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Ok(0)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let acct = PipeAcct::default();
        let err = write_counted(&mut Zero, b"x", |n| acct.add_in(n)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
        assert_eq!(acct.in_bytes(), 0);
    }

    #[test]
    fn acct_write_counts_partial_writes() {
        let acct = PipeAcct::default();
        let mut w = flaky(4);
        assert!(acct.write_out(&mut w, b"abcdef").is_err());
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (4, 0));

        let mut w = flaky(5);
        assert!(acct.write_in(&mut w, b"abcdef").is_err());
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (4, 5));

        let mut w = flaky(100);
        acct.write_out(&mut w, b"abcdef").unwrap();
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (10, 5));
    }

    #[test]
    fn started_is_the_first_data_movement() {
        // SAFETY: `req` is plain data, and zeroed is valid for what `started()` and
        // `take_pipelined()` read.
        let mut req: Box<ffi::req> = Box::new(unsafe { std::mem::zeroed() });
        let sock = TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: `req` outlives `preq`, which never reads `bo`; `client` never closes its fd, so
        // `sock` keeps owning the fd.
        let mut preq =
            unsafe { PipeRequest::new(&raw mut *req, std::ptr::null_mut(), sock.as_raw_fd()) };
        assert_eq!(preq.started(), None);
        let _ = preq.client(); // never starts the pipe
        assert_eq!(preq.started(), None);
        assert_eq!(preq.take_pipelined(), None); // zeroed req: htc is null
        let t = preq.started().expect("take_pipelined() starts the pipe");
        std::thread::sleep(Duration::from_millis(5));
        preq.acct().add_in(1);
        assert_eq!(preq.started(), Some(t)); // first one wins
    }

    #[test]
    fn counting_nothing_moves_nothing() {
        let acct = PipeAcct::default();
        acct.add_in(0);
        acct.add_out(0);
        acct.add_bereq_hdrbytes(0);
        assert_eq!(acct.t_first.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(acct.t_last(), None);
    }

    #[test]
    fn t_last_is_monotonic_and_only_moves_forward() {
        let acct = PipeAcct::default();
        let before = std::time::Instant::now();
        acct.add_bereq_hdrbytes(10); // headers start the pipe, but are not traffic
        assert_eq!(acct.t_last(), None);
        acct.add_in(1);
        let first = acct.t_last().unwrap();
        assert!(first >= before && first <= std::time::Instant::now());
        std::thread::sleep(Duration::from_millis(2));
        acct.add_out(1);
        assert!(acct.t_last().unwrap() > first);
    }

    #[test]
    fn bereq_header_writes_count_partial_writes() {
        let acct = PipeAcct::default();
        let mut w = flaky(4);
        assert!(acct.write_bereq_hdr(&mut w, b"abcdef").is_err());
        assert_eq!(acct.bereq_hdrbytes(), 4);
        assert_eq!((acct.in_bytes(), acct.out_bytes()), (0, 0));
    }

    #[test]
    fn forward_counts_body_as_out_and_pipelined_as_in() {
        let body: [&[u8]; 2] = [b"abc", b"de"];

        let acct = PipeAcct::default();
        let mut w = flaky(100);
        forward(&mut w, &body, || Some(&b"0123"[..]), &acct).unwrap();
        assert_eq!(w.written, b"abcde0123");
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (5, 4));

        // Fails in the pipelined bytes: the sent prefix is "in".
        let acct = PipeAcct::default();
        let mut w = flaky(7);
        assert!(forward(&mut w, &body, || Some(&b"0123"[..]), &acct).is_err());
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (5, 2));

        // Fails in the body: the sent prefix is "out", and the pipelined bytes are not taken.
        let acct = PipeAcct::default();
        let mut w = flaky(4);
        let res = forward(&mut w, &body, || panic!("taken after a failed body"), &acct);
        assert!(res.is_err());
        assert_eq!((acct.out_bytes(), acct.in_bytes()), (4, 0));
    }
}

#![expect(clippy::unnecessary_wraps)]

use std::ffi::CStr;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use varnish::vcl::{
    Backend, Ctx, FetchProcCtx, FetchProcessor, HttpHeaders, InitResult, LogTag, PipeRefused,
    PipeRequest, PullResult, StreamClose, VclBackend, VclResult,
};
use varnish::vmod;

varnish::run_vtc_tests!("tests/*.vtc");

/// Test vmod
#[vmod(docs = "README.md")]
mod rustest {
    use std::ffi::CStr;
    use std::io::Write;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::time::Duration;

    use varnish::ffi::{VCL_BACKEND, VCL_BLOB, VCL_STRING};
    use varnish::vcl::{
        Backend, CowProbe, Ctx, Event, FetchFilters, Probe, Request, VclError, Workspace,
    };

    use super::{NoPipeBackend, NoPipeTest, PipeBackend, PipeTest, VFPTest, ASYNC_PIPE_GO};

    /// A backend whose `pipe()` answers on the client connection itself, to
    /// test how the framework hands the client stream to `VclBackend::pipe()`
    impl PipeTest {
        pub fn new_pipe_backend(ctx: &mut Ctx, #[vcl_name] name: &str) -> Result<Self, VclError> {
            let backend = Backend::new(ctx, "pipe_test", name, PipeBackend, false)?;
            Ok(PipeTest { backend })
        }

        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }
    }

    /// A backend that doesn't implement `pipe()`, to test the default one
    impl NoPipeTest {
        pub fn new_no_pipe_backend(
            ctx: &mut Ctx,
            #[vcl_name] name: &str,
        ) -> Result<Self, VclError> {
            let backend = Backend::new(ctx, "no_pipe_test", name, NoPipeBackend, false)?;
            Ok(NoPipeTest { backend })
        }

        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }
    }

    pub fn set_hdr(ctx: &mut Ctx, name: &str, value: &str) -> Result<(), VclError> {
        if let Some(ref mut req) = ctx.http_req {
            Ok(req.set_header(name, value)?)
        } else {
            Err("http_req isn't accessible".into())
        }
    }

    pub fn unset_hdr(ctx: &mut Ctx, name: &str) -> Result<(), &'static str> {
        if let Some(ref mut req) = ctx.http_req {
            req.unset_header(name);
            Ok(())
        } else {
            Err("http_req isn't accessible")
        }
    }

    pub fn set_url(ctx: &mut Ctx, url: &str) -> Result<(), VclError> {
        if let Some(ref mut req) = ctx.http_req {
            Ok(req.set_url(url)?)
        } else {
            Err("http_req isn't accessible".into())
        }
    }

    pub unsafe fn ws_reserve(ws: &mut Workspace, s: &str) -> Result<VCL_STRING, &'static str> {
        let mut buf = ws.vcl_string_builder().map_err(|_| "workspace issue")?;
        match write!(buf, "{s} {s} {s}") {
            Ok(()) => {
                let buffer = buf.finish();
                let res = CStr::from_ptr(buffer.0);
                // Note that count_bytes does NOT include nul terminator
                assert_eq!(res.count_bytes(), 3 * s.len() + 2);
                Ok(buffer)
            }
            _ => Err("workspace issue"),
        }
    }

    /// Fail a huge workspace allocation, then return a short string: string returns must still
    /// work after an earlier allocation failed.
    pub fn ws_fallback(ws: &mut Workspace) -> String {
        let huge = std::num::NonZeroUsize::new(1 << 30).expect("non-zero");
        assert!(ws.allocate(huge).is_err());
        "fallback".to_string()
    }

    pub fn out_str() -> &'static str {
        "str"
    }

    pub fn out_res_str() -> Result<&'static str, &'static str> {
        Ok("str")
    }

    pub fn out_string() -> String {
        "str".to_owned()
    }

    pub fn out_res_string() -> Result<String, &'static str> {
        Ok("str".to_owned())
    }

    pub fn out_bool() -> bool {
        true
    }

    pub fn out_res_bool() -> Result<bool, &'static str> {
        Ok(true)
    }

    pub fn out_duration() -> Duration {
        Duration::new(0, 0)
    }

    pub fn out_res_duration() -> Result<Duration, &'static str> {
        Ok(Duration::new(0, 0))
    }

    pub fn build_ip4() -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(12, 34, 56, 78)), 9012)
    }

    pub fn build_ip6() -> SocketAddr {
        SocketAddr::new(
            IpAddr::V6(Ipv6Addr::new(
                0x1234, 0x5678, 0x9012, 0x3456, 0x7890, 0x1111, 0x2222, 0x3333,
            )),
            4444,
        )
    }

    pub fn print_ip(maybe_ip: Option<SocketAddr>) -> String {
        match maybe_ip {
            None => "0.0.0.0".to_string(),
            Some(ip) => ip.to_string(),
        }
    }

    // this is a pretty terrible idea, the request body is probably big, and your workspace is tiny,
    // but hey, it's a test function
    pub unsafe fn req_body(ctx: &mut Ctx) -> Result<VCL_STRING, VclError> {
        // open a ws reservation and blast the body into it
        let mut buf = ctx.ws.vcl_string_builder()?;
        for chunk in ctx.cached_req_body()? {
            buf.write_all(chunk).map_err(|_| "workspace issue")?;
        }
        Ok(buf.finish())
    }

    /// Read the request body via `Ctx::req_body` and return it as a `String`.
    ///
    /// Fails if the body isn't valid UTF-8.
    ///
    /// Works from both backend context (`vcl_backend_fetch`/`vcl_backend_response`/
    /// `vcl_backend_error` - reads `bereq`'s body) and client context (`vcl_recv` and
    /// later, before any backend is involved - reads `req`'s body directly). Fails
    /// gracefully when called from neither context at all (`req_body_state` itself
    /// returns `Err` there - e.g. `vcl_init`/`vcl_fini`, not exercised by this
    /// crate's own tests, since a failing vmod call there fails VCL *loading*
    /// itself, not a per-request task, so it can't share a VCL with the other cases
    /// below), and also from client context if an uncached body was already
    /// consumed by an earlier read (a real backend fetch forwarding it upstream, or
    /// a prior call here) - there, `req_body_state` itself still reports
    /// `Ok(BodyState::Taken)`, it's this function's own read that then fails - see
    /// `tests/test16.vtc`'s c10. `vcl_pipe` is the one exception where it doesn't
    /// fail: `bo` is non-null but body-less there, so the call harmlessly succeeds
    /// with an empty result instead (see `tests/test16.vtc`/`test17.vtc`, which
    /// exercise every per-request `vcl_*` subroutine and document each case).
    pub fn req_body_as_string(ctx: &mut Ctx) -> Result<String, VclError> {
        let mut buf = Vec::new();
        ctx.req_body(&mut buf)?;
        String::from_utf8(buf).map_err(|e| e.utf8_error().into())
    }

    /// Debug helper: `Ctx::req_body_state()`'s result as a `String`, never fails.
    pub fn req_body_state_as_string(ctx: &mut Ctx) -> String {
        format!("{:?}", ctx.req_body_state())
    }

    pub fn default_arg(#[default("foo")] arg: &str) -> &str {
        arg
    }

    pub fn cowprobe_prop(probe: Option<CowProbe<'_>>) -> String {
        probe_prop(probe.map(|v| v.to_owned()))
    }

    pub fn probe_prop(probe: Option<Probe>) -> String {
        match probe {
            Some(probe) => format!(
                "{}-{}-{}-{}-{}-{}",
                match probe.request {
                    Request::Url(url) => format!("url:{url}"),
                    Request::Text(text) => format!("text:{text}"),
                },
                probe.threshold,
                probe.timeout.as_secs(),
                probe.interval.as_secs(),
                probe.initial,
                probe.window
            ),
            None => "no probe".to_string(),
        }
    }

    pub fn weaken_etag(ctx: &mut Ctx) -> Result<(), VclError> {
        if let Some(ref mut req) = ctx.http_req {
            req.weaken_etag()
        } else {
            Err("http_req isn't accessible".into())
        }
    }

    pub fn hash_always_miss(ctx: &Ctx) -> bool {
        ctx.req().is_some_and(varnish::vcl::Req::hash_always_miss)
    }

    pub fn set_hash_always_miss(ctx: &mut Ctx, val: bool) {
        if let Some(r) = ctx.req_mut() {
            r.set_hash_always_miss(val);
        }
    }

    pub fn hash_ignore_busy(ctx: &Ctx) -> bool {
        ctx.req().is_some_and(varnish::vcl::Req::hash_ignore_busy)
    }

    pub fn set_hash_ignore_busy(ctx: &mut Ctx, val: bool) {
        if let Some(r) = ctx.req_mut() {
            r.set_hash_ignore_busy(val);
        }
    }

    pub fn hash_ignore_vary(ctx: &Ctx) -> bool {
        ctx.req().is_some_and(varnish::vcl::Req::hash_ignore_vary)
    }

    pub fn set_hash_ignore_vary(ctx: &mut Ctx, val: bool) {
        if let Some(r) = ctx.req_mut() {
            r.set_hash_ignore_vary(val);
        }
    }

    pub fn merge_all_names(ctx: &Ctx) -> String {
        let mut s = String::new();
        for (k, _) in ctx
            .http_req
            .as_ref()
            .expect("merge_all_names is only available in a client context")
        {
            s += k;
        }
        s
    }

    pub unsafe fn copy_blob(ws: &mut Workspace) -> Result<VCL_BLOB, VclError> {
        ws.copy_blob(b"hello blob")
    }

    pub fn local_socket(ctx: &Ctx) -> Option<String> {
        ctx.local_socket().ok().map(str::to_owned)
    }

    pub fn local_endpoint(ctx: &Ctx) -> Option<String> {
        ctx.local_endpoint().ok().map(str::to_owned)
    }

    /// Let the thread started by a `PipeTest` backend for `/async` send its
    /// response
    pub fn release_async_pipe() {
        *ASYNC_PIPE_GO.0.lock().unwrap() = true;
        ASYNC_PIPE_GO.1.notify_all();
    }

    #[event]
    pub fn event(event: Event, vfp: &mut FetchFilters) {
        if let Event::Load = event {
            vfp.register::<VFPTest>();
        }
    }
}

// Test issue 20 - null pointer drop
struct VFPTest {
    _buffer: Vec<u8>,
}

// Force a pass here to test to make sure that fini does not panic due to a null priv1 member
impl FetchProcessor for VFPTest {
    fn name() -> &'static CStr {
        c"vfptest"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Pass
    }

    fn pull(&mut self, _: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        PullResult::Err
    }
}

struct PipeTest {
    backend: Backend<PipeBackend, ()>,
}

/// Not a real pipe: there's no backend to relay to. `pipe()` talks to the
/// client itself, which is enough to check that the stream is usable and that
/// Varnish, which owns the fd, is still the one closing it once `pipe()`
/// returns. What it does depends on bereq's URL:
/// - `/echo`: answer `ready`, read 5 more bytes from the client, and send
///   them back in a second response
/// - `/preamble`: answer with what Varnish already consumed from the client
///   (`PipeRequest::forward_preamble()`) as the body
/// - `/async`: return right away, and answer from another thread, on a
///   duplicate of the connection, once `rustest.release_async_pipe()` is
///   called
/// - `/pipelined`: answer with what `PipeRequest::take_pipelined()` returns, called twice
/// - `/preamble-twice`: call `PipeRequest::forward_preamble()` twice, and answer with the
///   preamble and the error of the second call
/// - `/deadline`: answer with how far `PipeRequest::deadline()` is, in seconds, or `none`
/// - `/refuse-late`: send a response, which starts the pipe, then return `PipeRefused`, too
///   late: the framework logs it, still accounts the pipe, and ends with `TxError`
/// - anything else: answer with the URL as the body
///
/// What goes through `pipe()` is counted in the `PipeAcct`.
struct PipeBackend;

/// Set by `rustest.release_async_pipe()`, so that a test decides when the
/// `/async` thread answers: after Varnish closed its own descriptor.
static ASYNC_PIPE_GO: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

fn response(body: &[u8]) -> Vec<u8> {
    let mut resp = format!(
        "HTTP/1.1 200 OK\r\nx-piped: 1\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    resp.extend_from_slice(body);
    resp
}

/// Send a response to the client, counting what reaches it
fn respond(req: &PipeRequest<'_>, body: &[u8]) -> io::Result<()> {
    req.acct().write_out(req.client(), &response(body))
}

impl PipeBackend {
    fn converse(url: &str, req: &mut PipeRequest<'_>) -> io::Result<()> {
        match url {
            "/echo" => {
                respond(req, b"ready")?;
                let mut buf = [0; 5];
                req.client().read_exact(&mut buf)?;
                req.acct().add_in(5);
                respond(req, &buf)
            }
            "/preamble" => {
                let mut preamble = Vec::new();
                req.forward_preamble(&mut preamble)?;
                respond(req, &preamble)
            }
            "/async" => {
                let mut owned = TcpStream::from(req.client().try_clone_to_owned()?);
                thread::spawn(move || {
                    // Don't outlive the test if nobody releases us: the vmod
                    // gets unloaded at some point.
                    let (go, cond) = &ASYNC_PIPE_GO;
                    let (mut go, _) = cond
                        .wait_timeout_while(go.lock().unwrap(), Duration::from_secs(5), |go| !*go)
                        .unwrap();
                    if *go {
                        // single-use: a second /async must wait for its own release
                        *go = false;
                        drop(go);
                        let _ = owned.write_all(&response(b"async"));
                    }
                });
                Ok(())
            }
            "/pipelined" => {
                let first = req.take_pipelined().unwrap_or_default();
                req.acct().add_in(first.len() as u64);
                let second = req.take_pipelined().map_or("none", |_| "some");
                let mut body = first.to_vec();
                body.extend_from_slice(format!(", then {second}").as_bytes());
                respond(req, &body)
            }
            "/preamble-twice" => {
                let mut body = Vec::new();
                req.forward_preamble(&mut body)?;
                let mut again = Vec::new();
                let second = match req.forward_preamble(&mut again) {
                    Ok(()) => "ok".to_owned(),
                    Err(e) => e.to_string(),
                };
                body.extend_from_slice(format!(", then {second}").as_bytes());
                body.extend_from_slice(&again);
                respond(req, &body)
            }
            "/deadline" => {
                let left = req.deadline().map_or("none".to_owned(), |d| {
                    let left = d.duration_since(SystemTime::now()).unwrap_or_default();
                    format!("{:.0}", left.as_secs_f64())
                });
                respond(req, left.as_bytes())
            }
            "/refuse-late" => respond(req, b"late"),
            _ => respond(req, url.as_bytes()),
        }
    }
}

impl VclBackend<()> for PipeBackend {
    fn get_response(&self, _: &mut Ctx) -> VclResult<Option<()>> {
        Ok(None)
    }

    fn pipe(&self, ctx: &mut Ctx, req: &mut PipeRequest<'_>) -> Result<StreamClose, PipeRefused> {
        let url = ctx.http_bereq.as_ref().and_then(HttpHeaders::url);
        let Some(url) = url.map(|u| String::from_utf8_lossy(u.as_ref()).into_owned()) else {
            ctx.log(LogTag::Error, "pipe failed: no bereq URL");
            return Ok(StreamClose::TxError);
        };
        match Self::converse(&url, req) {
            Ok(()) if url == "/refuse-late" => Err(PipeRefused),
            Ok(()) => Ok(StreamClose::TxPipe),
            Err(e) => {
                // with the kind: an expired SO_RCVTIMEO is a WouldBlock
                ctx.log(LogTag::Error, format!("pipe failed ({:?}): {e}", e.kind()));
                Ok(StreamClose::TxError)
            }
        }
    }
}

struct NoPipeTest {
    backend: Backend<NoPipeBackend, ()>,
}

/// Relies on the default `VclBackend::pipe()`, which refuses to pipe.
struct NoPipeBackend;

impl VclBackend<()> for NoPipeBackend {
    fn get_response(&self, _: &mut Ctx) -> VclResult<Option<()>> {
        Ok(None)
    }
}

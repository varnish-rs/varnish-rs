#![expect(clippy::unnecessary_wraps)]

use std::ffi::{CStr, CString};
use std::io::Write;
use std::net::TcpStream;
use std::num::NonZeroUsize;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::SystemTime;

use varnish::vcl::{
    Backend, BackendRef, Ctx, DeliveryProcCtx, DeliveryProcessor, Director, FetchProcCtx,
    FetchProcessor, HttpHeaders, InitResult, LogTag, ProbeResult, PullResult, PushResult,
    StreamClose, VclBackend, VclDirector, VclError, VclResponse, VclResult, VdpAction,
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
        Backend, CowProbe, Ctx, DeliveryFilters, Director, Event, FetchFilters, Probe, Request,
        VclError, Workspace,
    };

    use super::{
        DefaultReportDirector, DefaultReportDirectorTest, DropBackend, DropTest, FailBodyBackend,
        FailBodyTest, FailingEvents, NoPipeBackend, NoPipeTest, PipeBackend, PipeTest, VFPTest,
        VdpFailInit, VdpFailPush, VdpForward, VdpMsg, VdpMsgIgnored, VdpMsgInit, VdpMsgInitErr,
        VdpPass, VfpFailInit, VfpFailPull, VfpForward, VfpMsg, VfpMsgIgnored, VfpMsgInit,
        VfpMsgInitErr, VfpTooLong,
    };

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

    use super::VscTest;

    /// A VSC segment whose prefix is given in VCL, to test how `Vsc::new()` names it
    impl VscTest {
        pub fn new_vsc(prefix: &str) -> Self {
            VscTest {
                stats: varnish::Vsc::new("rustest", prefix),
            }
        }

        pub fn inc(&self) {
            self.stats
                .hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Attach a `MetricsReader` to `work_dir`, then create and destroy a VSC segment. Returns how
    /// many times its counter was listed before, between and after, as seen by calling
    /// `MetricsReader::update()` each time.
    pub fn metrics_reader_update(work_dir: &str) -> Result<String, VclError> {
        fn count(reader: &mut varnish::MetricsReader) -> usize {
            reader.update();
            let names = reader.stats().values().map(|m| m.name);
            names.filter(|n| *n == "rustest.late.hits").count()
        }

        let mut reader = varnish::MetricsReaderBuilder::new()
            .work_dir(std::path::Path::new(work_dir))
            .map_err(|e| e.to_string())?
            .build()?;
        let before = count(&mut reader);
        let late = varnish::Vsc::<super::VscTestStats>::new("rustest", "late");
        let created = count(&mut reader);
        drop(late);
        let destroyed = count(&mut reader);
        Ok(format!("{before} {created} {destroyed}"))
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

    use super::{GetIpBackend, GetIpTest};

    /// A backend whose response gives a fixed address through `VclResponse::get_ip()`, or that
    /// has no response object at all, to test `beresp.backend.ip`
    impl GetIpTest {
        pub fn new_getip_backend(
            ctx: &mut Ctx,
            #[vcl_name] name: &str,
            has_response: bool,
        ) -> Result<Self, VclError> {
            let backend = Backend::new(
                ctx,
                "getip_test",
                name,
                GetIpBackend { has_response },
                false,
            )?;
            Ok(GetIpTest { backend })
        }

        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }
    }

    use super::{DupFilterTest, VdpDupName, VfpDupName};

    /// Registers a filter under a name that is already used, to test that the VCL is refused
    impl DupFilterTest {
        pub fn new_dup_filter(
            vfp: &mut FetchFilters,
            vdp: &mut DeliveryFilters,
            delivery: bool,
        ) -> Self {
            if delivery {
                vdp.register::<VdpDupName>();
            } else {
                vfp.register::<VfpDupName>();
            }
            DupFilterTest
        }
    }

    /// A backend whose response body fails after the first chunk, or whose `read()` returns more
    /// than its buffer holds, to test that the fetch fails
    impl FailBodyTest {
        pub fn new_fail_body_backend(
            ctx: &mut Ctx,
            #[vcl_name] name: &str,
            #[default(false)] too_long: bool,
        ) -> Result<Self, VclError> {
            let backend = Backend::new(
                ctx,
                "fail_body_test",
                name,
                FailBodyBackend { too_long },
                false,
            )?;
            Ok(FailBodyTest { backend })
        }

        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }
    }

    /// A backend that leaves room in the workspace for only `allocs` of the allocations needed
    /// to set up a response body, to test that the response object is dropped when they fail.
    /// With 4 or more, the workspace is left alone
    impl DropTest {
        pub fn new_drop_backend(
            ctx: &mut Ctx,
            #[vcl_name] name: &str,
            allocs: i64,
        ) -> Result<Self, VclError> {
            let drops = std::sync::Arc::default();
            let backend = DropBackend {
                allocs: usize::try_from(allocs).map_err(|e| e.to_string())?,
                drops: std::sync::Arc::clone(&drops),
            };
            let backend = Backend::new(ctx, super::DROP_TYPE, name, backend, false)?;
            Ok(DropTest { backend, drops })
        }

        pub unsafe fn backend(&self) -> VCL_BACKEND {
            self.backend.as_ref().vcl_ptr()
        }

        /// How many response objects of this backend have been dropped
        pub fn drops(&self) -> i64 {
            let drops = self.drops.load(std::sync::atomic::Ordering::SeqCst);
            i64::try_from(drops).unwrap_or(i64::MAX)
        }
    }

    /// A director that keeps the default `report*()` callbacks, to test `backend.list`
    impl DefaultReportDirectorTest {
        pub fn new_default_report_director(
            ctx: &mut Ctx,
            #[vcl_name] name: &str,
        ) -> Result<Self, VclError> {
            let director = Director::new(ctx, "default_report_test", name, DefaultReportDirector)?;
            Ok(DefaultReportDirectorTest { director })
        }
    }

    use super::NullOkTest;

    /// An object that VCL may leave uncreated, to test `this: Option<&Self>`
    impl NullOkTest {
        pub fn new_null_ok(name: &str) -> Self {
            NullOkTest(name.to_string())
        }

        /// The object's name, the number of calls made in this task, and `suffix`
        pub fn describe(
            this: Option<&Self>,
            #[shared_per_task] calls: &mut Option<Box<i64>>,
            suffix: Option<&str>,
        ) -> String {
            let calls = calls.get_or_insert_with(Default::default);
            **calls += 1;
            let name = this.map(|obj| obj.0.as_str());
            format!("{name:?} {calls} {suffix:?}")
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
        Duration::from_millis(1500)
    }

    pub fn out_res_duration() -> Result<Duration, &'static str> {
        Ok(Duration::from_millis(1500))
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

    /// VCL can omit all the arguments. The first two then get their default, the last one is `None`
    pub fn optional_defaults(
        #[default(5)] n: Option<i64>,
        #[default("foo")] s: Option<&str>,
        no_default: Option<i64>,
    ) -> String {
        format!("{n:?} {s:?} {no_default:?}")
    }

    /// The name of the argument is a keyword in Rust. All the arguments are mandatory.
    pub fn keyword_arg(r#type: i64) -> i64 {
        r#type
    }

    /// The name of the 1st argument is a keyword in Rust, of the 2nd in C, of the 3rd in both.
    pub fn keyword_args(r#type: i64, default: Option<i64>, r#static: Option<&str>) -> String {
        format!("{type} {default:?} {static:?}")
    }

    /// Return the sum of the numbers given in the current task. The shared argument, that VCL
    /// doesn't see, is in the same C struct as the optional one.
    pub fn keyword_shared(
        #[shared_per_task] r#static: &mut Option<Box<i64>>,
        r#type: Option<i64>,
    ) -> i64 {
        let sum = r#static.get_or_insert_with(Box::default);
        **sum += r#type.unwrap_or(0);
        **sum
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

    /// Every field of `probe`, or of `Probe::default()` without one
    pub fn probe_or_default(probe: Option<Probe>) -> String {
        format!("{:?}", probe.unwrap_or_default())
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

    /// Create a counter whose name isn't valid UTF-8, and return that name as listed by a
    /// `MetricsReader` attached to `work_dir`
    pub fn metrics_reader_latin1(work_dir: &str) -> Result<String, VclError> {
        // `VRT_VSC_Destroy()` wants the pointer that `VRT_VSC_Alloc()` got
        let class = c"rustest".as_ptr();
        // `Vsc::new()` only takes UTF-8, unlike the C function
        let metadata = <super::VscTestStats as varnish::VscMetric>::get_metadata();
        let mut seg = std::ptr::null_mut();
        unsafe {
            varnish::ffi::VRT_VSC_Alloc(
                std::ptr::null_mut(),
                &raw mut seg,
                class,
                size_of::<super::VscTestStats>(),
                metadata.as_ptr().cast(),
                metadata.to_bytes_with_nul().len(),
                c"%s".as_ptr(),
                c"caf\xe9".as_ptr(),
            );
        }

        let mut reader = varnish::MetricsReaderBuilder::new()
            .work_dir(std::path::Path::new(work_dir))
            .map_err(|e| e.to_string())?
            .build()?;
        reader.update();
        let name = reader
            .stats()
            .values()
            .map(|m| m.name)
            .find(|n| n.starts_with("rustest.caf"))
            .map(str::to_owned);
        drop(reader);

        unsafe { varnish::ffi::VRT_VSC_Destroy(class, seg) };
        name.ok_or_else(|| "counter not listed".into())
    }

    /// Create a counter whose metadata fills its segment up to a page boundary, and tell whether
    /// the copy of it in `work_dir` is NUL-terminated
    pub fn vsc_metadata_nul(work_dir: &str) -> Result<bool, VclError> {
        let _vsc = varnish::Vsc::<super::PageSizedStats>::new("rustest", "page");
        let dir = std::path::Path::new(work_dir).join("_.vsm_child");
        let mut docs = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("_.StatDoc.")
            {
                docs.push(std::fs::read(entry.path()).map_err(|e| e.to_string())?);
            }
        }
        docs.retain(|doc| {
            doc.len() > 60_000 && String::from_utf8_lossy(doc).contains("VscTestStats")
        });
        Ok(!docs.is_empty() && docs.iter().all(|doc| doc.ends_with(b"\0")))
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

    pub unsafe fn build_blob(ws: &mut Workspace) -> Result<VCL_BLOB, VclError> {
        let mut buf = ws.vcl_blob_builder()?;
        buf.extend_from_slice(b"hello blob")?;
        Ok(buf.finish())
    }

    pub fn local_socket(ctx: &Ctx) -> Option<String> {
        ctx.local_socket().ok().map(str::to_owned)
    }

    pub fn local_endpoint(ctx: &Ctx) -> Option<String> {
        ctx.local_endpoint().ok().map(str::to_owned)
    }

    /// Build a `MetricsReader` on `work_dir` and drop it, `n` times. Returns how many of them
    /// attached to a running Varnish, and how many file descriptors each one left open.
    pub fn metrics_reader_fds(work_dir: &str, n: i64) -> Result<String, VclError> {
        fn open_fds() -> Result<i64, VclError> {
            let fds = std::fs::read_dir("/dev/fd").map_err(|e| e.to_string())?;
            Ok(i64::try_from(fds.count()).expect("fd count fits in an i64"))
        }

        let before = open_fds()?;
        let mut attached = 0;
        for _ in 0..n {
            let reader = varnish::MetricsReaderBuilder::new()
                .work_dir(std::path::Path::new(work_dir))
                .map_err(|e| e.to_string())?
                .patience(Some(Duration::ZERO))
                .build();
            attached += i64::from(reader.is_ok());
        }
        // per reader, so that descriptors opened by other threads in the meantime don't count
        let leaked = (open_fds()? - before) / n;
        Ok(format!("{attached} attached, {leaked} leaked"))
    }

    /// Make the event function of this VCL return an error on the listed events, e.g.
    /// `"Cold,Discard"`
    pub fn fail_on(#[shared_per_vcl] failing: Option<&FailingEvents>, events: &str) {
        if let Some(failing) = failing {
            let _ = failing.0.set(events.to_owned());
        }
    }

    #[event]
    pub fn event(
        #[shared_per_vcl] failing: &mut Option<Box<FailingEvents>>,
        event: Event,
        vfp: &mut FetchFilters,
        vdp: &mut DeliveryFilters,
    ) -> Result<(), String> {
        if let Event::Load = event {
            *failing = Some(Box::default());
            vfp.register::<VFPTest>();
            vfp.register::<VfpFailPull>();
            vfp.register::<VfpForward>();
            vfp.register::<VfpFailInit>();
            vdp.register::<VdpFailPush>();
            vdp.register::<VdpForward>();
            vdp.register::<VdpFailInit>();
            vdp.register::<VdpPass>();
            vfp.register::<VfpMsg>();
            vfp.register::<VfpMsgIgnored>();
            vfp.register::<VfpMsgInit>();
            vfp.register::<VfpMsgInitErr>();
            vfp.register::<VfpTooLong<false>>();
            vfp.register::<VfpTooLong<true>>();
            vdp.register::<VdpMsg>();
            vdp.register::<VdpMsgIgnored>();
            vdp.register::<VdpMsgInit>();
            vdp.register::<VdpMsgInitErr>();
        }
        let name = format!("{event:?}");
        match failing.as_ref().and_then(|f| f.0.get()) {
            Some(events) if events.contains(&name) => Err(format!("asked to fail on {name}")),
            _ => Ok(()),
        }
    }
}

/// The events that the event function of a VCL fails on, see `fail_on()`
#[derive(Default)]
pub struct FailingEvents(OnceLock<String>);

impl Drop for FailingEvents {
    fn drop(&mut self) {
        // Varnish drops the per-VCL state after the `Discard` event: tests wait for this line
        if let Some(events) = self.0.get() {
            varnish::vcl::log(LogTag::VclLog, format!("dropped, was failing on {events}"));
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

/// Relays the body unchanged, but returns `PullResult::Err` as soon as a pulled chunk contains
/// a `!`, so a test controls exactly when the fetch fails (e.g. after some data was streamed)
struct VfpFailPull;

impl FetchProcessor for VfpFailPull {
    fn name() -> &'static CStr {
        c"vfp_fail_pull"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Ok(VfpFailPull)
    }

    fn pull(&mut self, ctx: &mut FetchProcCtx, buf: &mut [u8]) -> PullResult {
        match ctx.pull(buf) {
            PullResult::Ok(n) | PullResult::End(n) if buf[..n].contains(&b'!') => PullResult::Err,
            res => res,
        }
    }
}

/// Relays whatever the processor below returns, errors included, to check that an error
/// coming from a lower processor is reported once, with its original message
struct VfpForward;

impl FetchProcessor for VfpForward {
    fn name() -> &'static CStr {
        c"vfp_forward"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Ok(VfpForward)
    }

    fn pull(&mut self, ctx: &mut FetchProcCtx, buf: &mut [u8]) -> PullResult {
        ctx.pull(buf)
    }
}

/// Refuses to start, to check that the error returned by `new()` fails the fetch and is logged
struct VfpFailInit;

impl FetchProcessor for VfpFailInit {
    fn name() -> &'static CStr {
        c"vfp_fail_init"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Err("vfp_fail_init: refusing to start".into())
    }

    fn pull(&mut self, _: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        // never called: new() always fails
        PullResult::Err
    }
}

/// Fails on its first call, to check that `PushResult::Err` stops the delivery and is logged
struct VdpFailPush;

impl DeliveryProcessor for VdpFailPush {
    fn name() -> &'static CStr {
        c"vdp_fail_push"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Ok(VdpFailPush)
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        PushResult::Err
    }
}

/// Relays everything to the next processor, errors included, to check that an error coming
/// from a lower processor is logged once, by the processor that raised it
struct VdpForward;

impl DeliveryProcessor for VdpForward {
    fn name() -> &'static CStr {
        c"vdp_forward"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Ok(VdpForward)
    }

    fn push(&mut self, ctx: &mut DeliveryProcCtx, act: VdpAction, buf: &[u8]) -> PushResult {
        ctx.push(act, buf)
    }
}

/// Refuses to start, to check that an `InitResult::Err` message is logged and the delivery fails
struct VdpFailInit;

impl DeliveryProcessor for VdpFailInit {
    fn name() -> &'static CStr {
        c"vdp_fail_init"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Err("vdp_fail_init: refusing to start".into())
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        // never called: new() always fails
        PushResult::Err
    }
}

/// Always bypassed, to check that `InitResult::Pass` lets the body through untouched
struct VdpPass;

impl DeliveryProcessor for VdpPass {
    fn name() -> &'static CStr {
        c"vdp_pass"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Pass
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        // never called: new() always passes; failing makes a wrong call visible
        PushResult::Err
    }
}

/// Fails with a custom message using `FetchProcCtx::error()`
struct VfpMsg;

impl FetchProcessor for VfpMsg {
    fn name() -> &'static CStr {
        c"vfp_msg"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Ok(VfpMsg)
    }

    fn pull(&mut self, ctx: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        ctx.error("vfp_msg: custom pull error")
    }
}

/// Calls `error()` but returns `Ok(0)`: the fetch must still fail, without panicking the child
struct VfpMsgIgnored;

impl FetchProcessor for VfpMsgIgnored {
    fn name() -> &'static CStr {
        c"vfp_msg_ignored"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Ok(VfpMsgIgnored)
    }

    fn pull(&mut self, ctx: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        let _ = ctx.error("vfp_msg_ignored: custom pull error");
        PullResult::Ok(0)
    }
}

/// Calls `error()` in `new()` but returns `Ok`: the fetch must still fail
struct VfpMsgInit;

impl FetchProcessor for VfpMsgInit {
    fn name() -> &'static CStr {
        c"vfp_msg_init"
    }

    fn new(_: &mut Ctx, vfp_ctx: &mut FetchProcCtx) -> InitResult<Self> {
        let _ = vfp_ctx.error("vfp_msg_init: custom init error");
        InitResult::Ok(VfpMsgInit)
    }

    fn pull(&mut self, _: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        // never called: new() always fails
        PullResult::Err
    }
}

/// Calls `error()` in `new()`, then also returns `Err`: only the first message is logged
struct VfpMsgInitErr;

impl FetchProcessor for VfpMsgInitErr {
    fn name() -> &'static CStr {
        c"vfp_msg_init_err"
    }

    fn new(_: &mut Ctx, vfp_ctx: &mut FetchProcCtx) -> InitResult<Self> {
        let _ = vfp_ctx.error("vfp_msg_init_err: first error");
        InitResult::Err("vfp_msg_init_err: second error".into())
    }

    fn pull(&mut self, _: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        // never called: new() always fails
        PullResult::Err
    }
}

/// Returns one byte more than `buf` holds, as `PullResult::End` or `PullResult::Ok`
struct VfpTooLong<const END: bool>;

impl<const END: bool> FetchProcessor for VfpTooLong<END> {
    fn name() -> &'static CStr {
        if END {
            c"vfp_too_long_end"
        } else {
            c"vfp_too_long"
        }
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        InitResult::Ok(VfpTooLong)
    }

    fn pull(&mut self, _: &mut FetchProcCtx, buf: &mut [u8]) -> PullResult {
        if END {
            PullResult::End(buf.len() + 1)
        } else {
            PullResult::Ok(buf.len() + 1)
        }
    }
}

struct DupFilterTest;

/// Has the name of `vfp_forward`, which Varnish compares ignoring the case
struct VfpDupName;

impl FetchProcessor for VfpDupName {
    fn name() -> &'static CStr {
        c"VFP_FORWARD"
    }

    fn new(_: &mut Ctx, _: &mut FetchProcCtx) -> InitResult<Self> {
        // never called: the VCL registering it is refused
        InitResult::Pass
    }

    fn pull(&mut self, _: &mut FetchProcCtx, _: &mut [u8]) -> PullResult {
        PullResult::Err
    }
}

/// Has the name of a processor built in Varnish
struct VdpDupName;

impl DeliveryProcessor for VdpDupName {
    fn name() -> &'static CStr {
        c"gunzip"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        // never called: the VCL registering it is refused
        InitResult::Pass
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        PushResult::Err
    }
}

/// Fails with a custom message using `DeliveryProcCtx::error()`
struct VdpMsg;

impl DeliveryProcessor for VdpMsg {
    fn name() -> &'static CStr {
        c"vdp_msg"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Ok(VdpMsg)
    }

    fn push(&mut self, ctx: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        ctx.error("vdp_msg: custom push error")
    }
}

/// Calls `error()` but returns `Ok`: the delivery must still fail
struct VdpMsgIgnored;

impl DeliveryProcessor for VdpMsgIgnored {
    fn name() -> &'static CStr {
        c"vdp_msg_ignored"
    }

    fn new(_: &mut Ctx, _: &mut DeliveryProcCtx) -> InitResult<Self> {
        InitResult::Ok(VdpMsgIgnored)
    }

    fn push(&mut self, ctx: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        let _ = ctx.error("vdp_msg_ignored: custom push error");
        PushResult::Ok
    }
}

/// Calls `error()` in `new()` but returns `Ok`: the delivery must still fail
struct VdpMsgInit;

impl DeliveryProcessor for VdpMsgInit {
    fn name() -> &'static CStr {
        c"vdp_msg_init"
    }

    fn new(_: &mut Ctx, vdp_ctx: &mut DeliveryProcCtx) -> InitResult<Self> {
        let _ = vdp_ctx.error("vdp_msg_init: custom init error");
        InitResult::Ok(VdpMsgInit)
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        // never called: new() always fails
        PushResult::Err
    }
}

/// Calls `error()` in `new()`, then also returns `Err`: only the first message is logged
struct VdpMsgInitErr;

impl DeliveryProcessor for VdpMsgInitErr {
    fn name() -> &'static CStr {
        c"vdp_msg_init_err"
    }

    fn new(_: &mut Ctx, vdp_ctx: &mut DeliveryProcCtx) -> InitResult<Self> {
        let _ = vdp_ctx.error("vdp_msg_init_err: first error");
        InitResult::Err("vdp_msg_init_err: second error".into())
    }

    fn push(&mut self, _: &mut DeliveryProcCtx, _: VdpAction, _: &[u8]) -> PushResult {
        // never called: new() always fails
        PushResult::Err
    }
}

#[derive(varnish::VscMetric)]
#[repr(C)] // required for correct memory layout
struct VscTestStats {
    /// Number of `inc()` calls
    #[counter]
    hits: std::sync::atomic::AtomicU64,
}

struct VscTest {
    stats: varnish::Vsc<VscTestStats>,
}

/// `VscTestStats`, with its metadata padded to end exactly on a page boundary
#[repr(transparent)]
struct PageSizedStats(VscTestStats);

unsafe impl varnish::VscMetric for PageSizedStats {
    fn get_metadata() -> &'static CStr {
        static METADATA: LazyLock<CString> = LazyLock::new(|| {
            let mut json = VscTestStats::get_metadata().to_bytes().to_vec();
            let overhead = unsafe { varnish::ffi::VRT_VSC_Overhead(0) };
            json.resize(65536 - overhead, b' ');
            CString::new(json).expect("no interior nul byte")
        });
        &METADATA
    }
}

struct PipeTest {
    backend: Backend<PipeBackend, ()>,
}

/// Not a real pipe: there's no backend to relay to. `pipe()` answers the
/// client itself with bereq's URL as the body, then drops the stream it was
/// handed. Varnish owns the fd and closes it once `pipe()` returns, so that
/// drop must not close it too.
struct PipeBackend;

impl VclBackend<()> for PipeBackend {
    fn get_response(&self, _: &mut Ctx) -> VclResult<Option<()>> {
        Ok(None)
    }

    fn pipe(&self, ctx: &mut Ctx, mut stream: TcpStream) -> StreamClose {
        let url = ctx.http_bereq.as_ref().and_then(HttpHeaders::url);
        let Some(url) = url.map(|u| String::from_utf8_lossy(u.as_ref()).into_owned()) else {
            ctx.log(LogTag::Error, "pipe failed: no bereq URL");
            return StreamClose::TxError;
        };
        let res = write!(
            stream,
            "HTTP/1.1 200 OK\r\nx-piped: 1\r\ncontent-length: {}\r\n\r\n{url}",
            url.len()
        )
        .and_then(|()| stream.flush());
        match res {
            Ok(()) => StreamClose::TxPipe,
            Err(e) => {
                ctx.log(LogTag::Error, format!("pipe failed: {e}"));
                StreamClose::TxError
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

struct GetIpTest {
    backend: Backend<GetIpBackend, GetIpResponse>,
}

/// Answers 200 with an empty body. With `has_response`, it comes with a `VclResponse` reporting
/// a fixed address; without, `get_response()` returns `Ok(None)`
struct GetIpBackend {
    has_response: bool,
}

impl VclBackend<GetIpResponse> for GetIpBackend {
    fn get_response(&self, _: &mut Ctx) -> VclResult<Option<GetIpResponse>> {
        Ok(self.has_response.then(|| GetIpResponse {
            addr: ([192, 0, 2, 1], 8080).into(),
        }))
    }
}

/// An empty body said to come from `addr`. It is not zero-sized on purpose: `get_ip()` has to
/// read through the pointer that the framework kept
struct GetIpResponse {
    addr: std::net::SocketAddr,
}

impl VclResponse for GetIpResponse {
    fn get_ip(&self) -> Result<Option<std::net::SocketAddr>, VclError> {
        Ok(Some(self.addr))
    }
}

struct FailBodyTest {
    backend: Backend<FailBodyBackend, FailBody>,
}

/// Answers 200 with a body that `FailBody` fails to produce in full
struct FailBodyBackend {
    too_long: bool,
}

impl VclBackend<FailBody> for FailBodyBackend {
    fn get_response(&self, ctx: &mut Ctx) -> VclResult<Option<FailBody>> {
        let beresp = ctx.http_beresp.as_mut().ok_or("fail_body: no beresp")?;
        beresp.set_status(200);
        Ok(Some(FailBody {
            first: true,
            too_long: self.too_long,
        }))
    }
}

/// Sends `01234`, then fails: the fetch must fail instead of keeping a truncated body.
/// With `too_long`, returns one byte more than `buf` holds instead
struct FailBody {
    first: bool,
    too_long: bool,
}

impl VclResponse for FailBody {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, VclError> {
        if self.too_long {
            return Ok(buf.len() + 1);
        }
        if !self.first {
            return Err("fail_body: read failed".into());
        }
        self.first = false;
        let chunk = b"01234";
        let n = chunk.len().min(buf.len());
        buf[..n].copy_from_slice(&chunk[..n]);
        Ok(n)
    }
}

struct DropTest {
    backend: Backend<DropBackend, DropResponse>,
    drops: Arc<std::sync::atomic::AtomicU64>,
}

/// Answers 200 with a chunked, empty body, after filling the workspace (see `DropTest`)
struct DropBackend {
    allocs: usize,
    drops: Arc<std::sync::atomic::AtomicU64>,
}

impl VclBackend<DropResponse> for DropBackend {
    fn get_response(&self, ctx: &mut Ctx) -> VclResult<Option<DropResponse>> {
        // before filling the workspace, as these may need some of it
        let beresp = ctx.http_beresp.as_mut().ok_or("drop: no beresp")?;
        beresp.set_status(200);
        beresp.set_proto("HTTP/1.1")?;

        if self.allocs < 4 {
            // What the framework then takes from the workspace, in order: the `http_conn`, the
            // `vfp`, the filter name (the backend type and its NUL) and, in `VFP_Push()`, the
            // `vfp_entry`. `WS_Alloc()` rounds each of them up to the size of a pointer
            let sizes = [
                size_of::<varnish::ffi::http_conn>(),
                size_of::<varnish::ffi::vfp>(),
                DROP_TYPE.len() + 1,
                size_of::<varnish::ffi::vfp_entry>(),
            ];
            let keep: usize = sizes
                .iter()
                .take(self.allocs)
                .map(|s| s.next_multiple_of(size_of::<usize>()))
                .sum();
            // SAFETY: `ws.raw` points to the workspace of this task, and nothing else reserves it
            let free = unsafe {
                let free = varnish::ffi::WS_ReserveAll(ctx.ws.raw);
                varnish::ffi::WS_Release(ctx.ws.raw, 0);
                free
            };
            let fill = usize::try_from(free)
                .ok()
                .and_then(|free| free.checked_sub(keep))
                .and_then(NonZeroUsize::new)
                .ok_or("drop: workspace too small")?;
            ctx.ws.allocate(fill)?;
        }

        Ok(Some(DropResponse {
            drops: Arc::clone(&self.drops),
        }))
    }
}

/// The backend type, which the framework also uses as the name of its fetch filter
const DROP_TYPE: &str = "drop_test";

/// Counts how many times it is dropped
struct DropResponse {
    drops: Arc<std::sync::atomic::AtomicU64>,
}

impl VclResponse for DropResponse {}

impl Drop for DropResponse {
    fn drop(&mut self) {
        self.drops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

struct DefaultReportDirectorTest {
    #[expect(dead_code)]
    director: Director<DefaultReportDirector>,
}

/// Keeps the default `report*()` callbacks, to test what `backend.list` prints for them.
struct DefaultReportDirector;

impl VclDirector for DefaultReportDirector {
    fn resolve(&self, _: &mut Ctx) -> Option<BackendRef> {
        None
    }

    fn probe(&self, _: &mut Ctx) -> ProbeResult {
        ProbeResult {
            healthy: true,
            last_changed: SystemTime::UNIX_EPOCH,
        }
    }
}

struct NullOkTest(String);

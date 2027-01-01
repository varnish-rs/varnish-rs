//! Expose the Varnish context [`vrt_ctx`] as a Rust object
//!
use std::ffi::{c_int, CStr};

use crate::ffi;
use crate::ffi::{vrt_ctx, VRT_call, VRT_check_call, VRT_fail, VRT_handled, VRT_CTX_MAGIC};
use crate::vcl::{
    subroutine::{Id, Subroutine},
    VclError, Workspace,
};

#[cfg(feature = "full")]
pub use full::{log, BodyState, TestCtx};

/// Precision for a `%.*s` argument: C reads an `int`, and ignores a negative one
pub(crate) fn printf_precision(len: usize) -> c_int {
    c_int::try_from(len).unwrap_or(c_int::MAX)
}

/// VCL context
///
/// A mutable reference to this structure is always passed to vmod functions and provides access to
/// the available HTTP objects, as well as the workspace.
///
/// This struct is a pure Rust structure, mirroring some of the C fields, so you should always use
/// the provided methods to interact with them. If they are not enough, the `raw` field is actually
/// the C original pointer that can be used to directly, and unsafely, act on the structure.
///
/// The `http_*` fields are only available with the `full` Cargo feature (enabled by default):
/// `HttpHeaders` reads `struct http` directly, and that layout is only part of the `cache.h` ABI.
/// vrt.h does provide header access through `VRT_GetHdr`, `VRT_SetHdr` and `VRT_UnsetHdr`
/// (in [`ffi`](crate::ffi), usable via `raw`), but no safe wrapper exists for them yet.
/// When present, which `http_*` are set will depend on which VCL sub routine the function is
/// called from.
///
#[cfg_attr(
    feature = "full",
    doc = r#"``` rust
# mod varnish { pub use varnish_sys::vcl; }
use varnish::vcl::Ctx;

fn foo(ctx: &Ctx) {
    if let Some(ref req) = ctx.http_req {
        for (name, value) in req {
            println!("header {name} has value {value:?}");
        }
    }
}
```"#
)]
#[derive(Debug)]
pub struct Ctx<'a> {
    pub raw: &'a mut vrt_ctx,
    #[cfg(feature = "full")]
    pub http_req: Option<crate::vcl::HttpHeaders<'a>>,
    #[cfg(feature = "full")]
    pub http_req_top: Option<crate::vcl::HttpHeaders<'a>>,
    #[cfg(feature = "full")]
    pub http_resp: Option<crate::vcl::HttpHeaders<'a>>,
    #[cfg(feature = "full")]
    pub http_bereq: Option<crate::vcl::HttpHeaders<'a>>,
    #[cfg(feature = "full")]
    pub http_beresp: Option<crate::vcl::HttpHeaders<'a>>,
    pub ws: Workspace<'a>,

    req: Option<Req<'a>>,
}

impl<'a> Ctx<'a> {
    /// Wrap a raw pointer into an object we can use.
    ///
    /// The pointer must be non-null, and the magic must match
    pub unsafe fn from_ptr(ptr: *const vrt_ctx) -> Self {
        Self::from_ref(
            ptr.cast_mut()
                .as_mut()
                .expect("vrt_ctx pointer must not be null"),
        )
    }

    /// Instantiate from a mutable reference to a [`vrt_ctx`].
    pub fn from_ref(raw: &'a mut vrt_ctx) -> Self {
        assert_eq!(raw.magic, VRT_CTX_MAGIC);
        Self {
            #[cfg(feature = "full")]
            http_req: crate::vcl::HttpHeaders::from_ptr(raw.http_req),
            #[cfg(feature = "full")]
            http_req_top: crate::vcl::HttpHeaders::from_ptr(raw.http_req_top),
            #[cfg(feature = "full")]
            http_resp: crate::vcl::HttpHeaders::from_ptr(raw.http_resp),
            #[cfg(feature = "full")]
            http_bereq: crate::vcl::HttpHeaders::from_ptr(raw.http_bereq),
            #[cfg(feature = "full")]
            http_beresp: crate::vcl::HttpHeaders::from_ptr(raw.http_beresp),
            ws: Workspace::from_ptr(raw.ws),
            req: unsafe { Req::from_ptr(raw.req) },
            raw,
        }
    }

    /// Log an error message and fail the current VCL task.
    ///
    /// Once the control goes back to Varnish, it will see that the transaction was marked as fail
    /// and will return a synthetic error to the client.
    ///
    /// Don't call it from an `#[event]` function on `Warm` or `Cold`: it panics the child. Return
    /// an `Err` instead.
    pub fn fail(&mut self, msg: impl Into<VclError>) {
        let msg = msg.into();
        let msg = msg.as_str();
        unsafe {
            VRT_fail(
                self.raw,
                c"%.*s".as_ptr(),
                printf_precision(msg.len()),
                msg.as_ptr(),
            );
        }
    }

    /// Return the name of the listener socket that received the current request.
    ///
    /// This corresponds to the VCL variable `local.socket` and returns the `-a` socket
    /// name (e.g., `"a0"`, `"http-80"`). Returns an `Err` if there is neither a client nor a
    /// backend request (e.g. in `vcl_init`), or if the name is non-UTF-8.
    pub fn local_socket(&self) -> Result<&'a str, VclError> {
        // we're breaking abstraction here, but the other ways are to just reimplement the
        // whole logic in rust (which is admittedly short), or to let the user crash
        if self.raw.req.is_null() && self.raw.bo.is_null() {
            return Err("local.socket isn't available in this context".into());
        }
        let raw = unsafe { ffi::VRT_r_local_socket(self.raw) };
        let cstr = <&CStr>::from(raw);
        Ok(cstr.to_str()?)
    }

    /// Return the address of the local endpoint that received the current request.
    ///
    /// This corresponds to the VCL variable `local.endpoint` and returns the address
    /// string (e.g., `"127.0.0.1:8080"`, `"/var/run/varnish.sock"`). Returns an `Err` if there
    /// is neither a client nor a backend request (e.g. in `vcl_init`), or if the value is
    /// non-UTF-8.
    // same notes as for local_socket
    pub fn local_endpoint(&self) -> Result<&'a str, VclError> {
        if self.raw.req.is_null() && self.raw.bo.is_null() {
            return Err("local.endpoint isn't available in this context".into());
        }
        let raw = unsafe { ffi::VRT_r_local_endpoint(self.raw) };
        let cstr = <&CStr>::from(raw);
        Ok(cstr.to_str()?)
    }

    /// Call a VCL subroutine.
    ///
    /// Returns `Ok(true)` if the request was handled after the call, `Ok(false)` otherwise.
    /// Returns `Err` if the subroutine cannot be called in the current context (e.g. wrong VCL
    /// state or incompatible subroutine type).
    /// If `Ok(true)` was returned, no other subroutine can be called, and doing so will result
    /// in a VCL error.
    pub fn call_sub(&mut self, sub: Subroutine) -> Result<bool, VclError> {
        self.check_call_sub(sub)?;
        unsafe { VRT_call(self.raw, sub.vcl_ptr()) };
        Ok(self.is_handled())
    }

    /// Check whether a VCL subroutine can be called in the current context.
    ///
    /// Returns `Ok(())` if the call is valid, or `Err` with the reason otherwise.
    pub fn check_call_sub(&self, sub: Subroutine) -> Result<(), VclError> {
        let result = unsafe { VRT_check_call(self.raw, sub.vcl_ptr()) };
        if result.0.is_null() {
            Ok(())
        } else {
            let msg = unsafe { CStr::from_ptr(result.0) }
                .to_string_lossy()
                .into_owned();
            Err(VclError::new(msg))
        }
    }

    /// Returns `true` if the current request has already been handled.
    /// If `true`, no other subroutine can be called, and doing so will result
    /// in a VCL error.
    pub fn is_handled(&self) -> bool {
        unsafe { VRT_handled(self.raw) != 0 }
    }

    /// Return the VCL subroutine currently executing in this context.
    ///
    /// # Panics
    /// Panics if `ctx.raw.method` doesn't match any known subroutine.
    /// Every real `vrt_ctx` must be stamped with exactly one method bit while a subroutine body runs.
    pub fn subroutine(&self) -> Id {
        Id::from_bitfield(self.raw.method)
            .expect("vrt_ctx.method must match a known VCL subroutine")
    }

    /// Return a shared reference to the client request object, if present.
    ///
    /// Returns `None` outside of client-facing VCL contexts (e.g. in backend subroutines).
    pub fn req(&self) -> Option<&Req<'_>> {
        self.req.as_ref()
    }

    /// Return a mutable reference to the client request object, if present.
    ///
    /// Returns `None` outside of client-facing VCL contexts (e.g. in backend subroutines).
    pub fn req_mut(&mut self) -> Option<&mut Req<'a>> {
        self.req.as_mut()
    }
}

/// Rust proxy for the C `req` struct.
/// Its methods provide getters and setters for various fields that control how the client request
/// is processed by Varnish.
#[derive(Debug)]
pub struct Req<'a> {
    // Under vrt, `ffi::req` is opaque, so nothing reads `raw` (all field-accessing methods
    // live in the `full`-only impl below) — it's still stored so `ctx.req()`/`req_mut()` work.
    #[cfg_attr(not(feature = "full"), allow(dead_code))]
    raw: &'a mut ffi::req,
}

impl Req<'_> {
    /// Wrap a raw pointer into an object we can use.
    pub(crate) unsafe fn from_ptr(p: *mut ffi::req) -> Option<Self> {
        Some(Req { raw: p.as_mut()? })
    }
}

impl Ctx<'_> {
    /// Report the error of an `#[event]` function, and give the value to return to Varnish
    #[doc(hidden)]
    pub fn event_error(&mut self, event: ffi::VclEvent, err: VclError) -> c_int {
        if event == ffi::VclEvent::Load {
            self.fail(err);
            return 1;
        }
        // `VRT_fail()` would panic the child on `Warm` and `Cold`
        let msg = format!("Event function failed on {event:?}: {}\n", err.as_str());
        #[cfg(feature = "full")]
        if event != ffi::VclEvent::Warm {
            self.log(crate::vcl::LogTag::VclError, msg.trim_end());
        } else if !self.raw.msg.is_null() {
            unsafe { ffi::VSB_bcat(self.raw.msg, msg.as_ptr().cast(), msg.len() as isize) };
        }
        // vrt.h has no function to write to `ctx.msg` or to the VSL: stderr ends up in the log
        // of the manager
        #[cfg(not(feature = "full"))]
        {
            use std::io::Write as _;
            let _ = std::io::stderr().write_all(msg.as_bytes());
        }
        // `Cold` and `Discard` can't fail
        c_int::from(event == ffi::VclEvent::Warm)
    }
}

/// This is an unsafe struct that holds the per-VCL state.
/// It must be public because it is used by the macro-generated code.
#[doc(hidden)]
#[derive(Debug)]
pub struct PerVclState<T> {
    #[cfg(feature = "full")]
    #[expect(clippy::vec_box)] // FIXME: we may want to rethink this
    pub fetch_filters: Vec<Box<ffi::vfp>>,
    #[cfg(feature = "full")]
    #[expect(clippy::vec_box)] // FIXME: we may want to rethink this
    pub delivery_filters: Vec<Box<ffi::vdp>>,
    pub user_data: Option<Box<T>>,
}

// Implement the default trait that works even when `T` does not impl `Default`.
impl<T> Default for PerVclState<T> {
    fn default() -> Self {
        Self {
            #[cfg(feature = "full")]
            fetch_filters: Vec::default(),
            #[cfg(feature = "full")]
            delivery_filters: Vec::default(),
            user_data: None,
        }
    }
}

impl<T> PerVclState<T> {
    pub fn get_user_data(&self) -> Option<&T> {
        self.user_data.as_ref().map(AsRef::as_ref)
    }
}

// Everything below needs cache.h-only APIs (VSL logging, VSA, request-body iteration, VSB,
// concrete `req`/`ws` field access) unavailable under the vrt-only surface. Grouped into one
// module so the `full` gate isn't repeated on every item.
#[cfg(feature = "full")]
mod full {
    use std::ffi::{c_int, c_uint, c_void};
    use std::io::{self, Write};
    use std::net::SocketAddr;

    use crate::ffi;
    use crate::ffi::{vrt_ctx, VRT_CTX_MAGIC};
    use crate::vcl::subroutine::Id;
    use crate::vcl::{sc_to_ptr, Acl, Buffer, LogTag, StreamClose, TestWS, VclError, VclResult};

    use super::{printf_precision, Ctx, Req};

    /// `VRB_Iterate()` callback of [`Ctx::cached_req_body()`]: add a chunk to the `Vec<&[u8]>` in `priv_`
    unsafe extern "C" fn chunk_collector(
        priv_: *mut c_void,
        _flush: c_uint,
        ptr: *const c_void,
        len: isize,
    ) -> c_int {
        // VRB_Iterate() may call with (NULL, 0), which from_raw_parts() does not accept
        if ptr.is_null() || len <= 0 {
            return 0;
        }
        let v = priv_
            .cast::<Vec<&[u8]>>()
            .as_mut()
            .expect("cached_req_body callback priv pointer must not be null");
        let buf = std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize);
        v.push(buf);
        0
    }

    /// The state of a request or response body, mirroring Varnish's `body_status_t`
    /// (see `tbl/body_status.h`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BodyState {
        /// No body.
        None,
        /// An error occurred while producing/reading the body.
        Error,
        /// Chunked transfer encoding; the length isn't known upfront.
        Chunked,
        /// A known length (e.g. `Content-Length`).
        Length,
        /// The body ends when the connection closes; the length isn't known upfront.
        Eof,
        /// The body has already been consumed by someone else.
        Taken,
        /// The body has been fully read and is cached as an object.
        Cached,
    }

    impl BodyState {
        fn from_raw(ptr: ffi::body_status_t) -> Self {
            unsafe {
                if ptr == ffi::BS_NONE.as_ptr() {
                    Self::None
                } else if ptr == ffi::BS_ERROR.as_ptr() {
                    Self::Error
                } else if ptr == ffi::BS_CHUNKED.as_ptr() {
                    Self::Chunked
                } else if ptr == ffi::BS_LENGTH.as_ptr() {
                    Self::Length
                } else if ptr == ffi::BS_EOF.as_ptr() {
                    Self::Eof
                } else if ptr == ffi::BS_TAKEN.as_ptr() {
                    Self::Taken
                } else if ptr == ffi::BS_CACHED.as_ptr() {
                    Self::Cached
                } else {
                    unreachable!("unknown body_status_t")
                }
            }
        }
    }

    /// State threaded through Varnish's body-iterate C callback via its `priv_` pointer.
    ///
    /// Used by [`Ctx::req_body`].
    struct BodyWriterState<'w, W: Write> {
        writer: &'w mut W,
        error: Option<io::Error>,
    }

    /// Bridges Varnish's body-iterate callback (`objiterate_f`) to `W::write_all`.
    ///
    /// Monomorphized per `W`. `ObjIterate`/`VRB_Iterate` call this synchronously
    /// and sequentially, so at most one `&mut` derived from `priv_` is ever live,
    /// and it never outlives that call. Used by [`Ctx::req_body`].
    ///
    /// The `ptr.is_null() || len <= 0` guard below means `W::write_all` (and thus
    /// a caller's own `Write` impl) is never invoked with an empty buffer through
    /// this path — callers of [`Ctx::req_body`] can rely on that when implementing
    /// `W`.
    unsafe extern "C" fn write_body_iterate<W: Write>(
        priv_: *mut c_void,
        _flush: c_uint,
        ptr: *const c_void,
        len: isize,
    ) -> c_int {
        if ptr.is_null() || len <= 0 {
            return 0;
        }
        let writer_state = priv_
            .cast::<BodyWriterState<W>>()
            .as_mut()
            .expect("body-iterate callback priv pointer must not be null");
        let buf = std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize);
        match writer_state.writer.write_all(buf) {
            Ok(()) => 0,
            Err(e) => {
                writer_state.error = Some(e);
                1
            }
        }
    }

    /// Resolves a completed `VRB_Iterate` call into [`Ctx::req_body`]'s return value: a
    /// captured writer error always takes priority over the raw C return code (`rv < 0`
    /// signals a stream-side failure instead).
    fn resolve_iterate_result<W: Write>(
        rv: isize,
        writer_state: &mut BodyWriterState<'_, W>,
        stream_err: &'static str,
    ) -> VclResult<bool> {
        if let Some(e) = writer_state.error.take() {
            return Err(e.to_string().into());
        }
        if rv < 0 {
            return Err(stream_err.into());
        }
        Ok(true)
    }

    impl<'a> Ctx<'a> {
        /// Log a message, attached to the current context
        pub fn log(&mut self, tag: LogTag, msg: impl AsRef<str>) {
            unsafe {
                let vsl = self.raw.vsl;
                if vsl.is_null() {
                    log(tag, msg);
                } else {
                    let msg = ffi::txt::from_str(msg.as_ref());
                    ffi::VSLbt(vsl, tag, msg);
                }
            }
        }

        /// Match an ACL against a provided address.
        pub fn acl_match(&self, acl: &Acl, addr: SocketAddr) -> bool {
            assert!(!acl.raw.0.is_null());

            unsafe {
                let sa_buf = crate::vcl::convert::ip_to_suckaddr(addr);
                ffi::VRT_acl_match(self.raw, acl.raw, ffi::VCL_IP(sa_buf.as_ptr().cast())) == 1
            }
        }

        /// Retrieve the cached request body as a list of byte slices.
        ///
        /// Returns slices pointing into the cached body object; each slice is a contiguous chunk of the body.
        /// Chunks are never empty: an empty body gives an empty `Vec`.
        /// Fails if the body has not been cached (i.e. `std.cache_req_body()` was not called in VCL
        /// before this subroutine ran).
        pub fn cached_req_body(&mut self) -> Result<Vec<&'a [u8]>, VclError> {
            let req = &mut *self.req.as_mut().ok_or("req object isn't available")?.raw;
            unsafe {
                if req.req_body_status != ffi::BS_CACHED.as_ptr() {
                    return Err("request body hasn't been previously cached".into());
                }
            }
            let mut v: Box<Vec<&'a [u8]>> = Box::default();
            let p: *mut Vec<&'a [u8]> = &raw mut *v;
            match unsafe {
                ffi::VRB_Iterate(
                    req.wrk,
                    req.vsl.as_mut_ptr(),
                    req,
                    Some(chunk_collector),
                    p.cast::<c_void>(),
                )
            } {
                0 => Ok(*v),
                _ => Err("req.body iteration failed".into()),
            }
        }

        /// Return the current state of the request body — `bereq`'s body from a
        /// backend context, or the client `req`'s body directly if called earlier
        /// (`vcl_recv` and later, before any backend is involved).
        ///
        /// From backend context (busyobj set - typically
        /// [`VclBackend::get_response`](crate::vcl::VclBackend::get_response)): if
        /// the body has already been cached as an object (e.g. after
        /// `std.cache_req_body()`, or on a fetch retry), returns
        /// [`BodyState::Cached`]; otherwise reflects the live client body's state,
        /// or [`BodyState::None`] if there is no client request to read from.
        ///
        /// From client context (no busyobj yet, e.g. `vcl_recv`/`vcl_hash`): reflects
        /// `req`'s own state directly - [`BodyState::Cached`] after
        /// `std.cache_req_body()`, otherwise whatever the live, not-yet-consumed
        /// client body's state is.
        pub fn req_body_state(&self) -> VclResult<BodyState> {
            if let Some(bo) = unsafe { self.raw.bo.as_ref() } {
                // mirrors V1F_SendReq's `AZ(bo->req)` in its `bo->bereq_body != NULL`
                // branch: a live `bo.req` and an already-cached `bo.bereq_body` are
                // normally mutually exclusive by the time a backend runs, but prefer
                // the cached body rather than assert the invariant, so an unexpected
                // combination degrades gracefully instead of panicking the worker.
                if !bo.bereq_body.is_null() {
                    return Ok(BodyState::Cached);
                }
                if !bo.req.is_null() {
                    return Ok(BodyState::from_raw(unsafe { (*bo.req).req_body_status }));
                }
                return Ok(BodyState::None);
            }
            if let Some(req) = self.req.as_ref() {
                return Ok(BodyState::from_raw(req.raw.req_body_status));
            }
            Err("req.body/bereq.body isn't available in this context".into())
        }

        /// Copy the request body into `writer` — `bereq`'s body from a backend
        /// context, or the client `req`'s body directly if called earlier
        /// (`vcl_recv` and later, before any backend is involved).
        ///
        /// From backend context (busyobj set - typically
        /// [`VclBackend::get_response`](crate::vcl::VclBackend::get_response)):
        /// transparently handles both a body already cached as an object (e.g.
        /// after `std.cache_req_body()`, or on a fetch retry) and a body streamed
        /// live from the client, hiding the underlying `ObjIterate`/`VRB_Iterate`
        /// choice and bookkeeping.
        ///
        /// From client context (no busyobj yet, e.g. `vcl_recv`/`vcl_hash`): reads
        /// `req`'s body directly, same `ObjIterate`/`VRB_Iterate` machinery, minus
        /// the busyobj-specific `no_retry`/`doclose` bookkeeping (there's no fetch
        /// yet to retry or close).
        ///
        /// **Read-once tradeoff**: per Varnish's own rule, an uncached body can be
        /// read exactly once - either by you here, or later by whatever backend
        /// ends up handling this request (a custom
        /// [`VclBackend::get_response`](crate::vcl::VclBackend::get_response),
        /// or a plain upstream backend forwarding it). Read it once in `vcl_recv`
        /// without caching first, and that *later* read fails
        /// (`BodyState::Taken`/an error), not this one. Call `std.cache_req_body()`
        /// before reading if the body needs to survive for a backend (or a retry)
        /// to read too - check first if you're not sure:
        ///
        /// ```
        /// # mod varnish { pub use varnish_sys::vcl; }
        /// # use varnish::vcl::{Ctx, BodyState};
        /// # fn f(ctx: &mut Ctx) -> Result<(), Box<dyn std::error::Error>> {
        /// match ctx.req_body_state()? {
        ///     BodyState::Cached => {
        ///         // safe: a cached body can be read here and still be read again
        ///         // later (by a backend, or after a retry).
        ///         let mut buf = Vec::new();
        ///         ctx.req_body(&mut buf)?;
        ///     }
        ///     BodyState::None => {
        ///         // no body at all - nothing to read, nothing to worry about.
        ///     }
        ///     BodyState::Length | BodyState::Chunked | BodyState::Eof => {
        ///         // live and not cached: reading now consumes it. Only do this if
        ///         // you're sure no backend/retry downstream also needs it, or call
        ///         // `std.cache_req_body()` first if they might.
        ///     }
        ///     BodyState::Taken | BodyState::Error => {
        ///         // already gone (consumed elsewhere) or failed - nothing left to read.
        ///     }
        /// }
        /// # Ok(()) }
        /// ```
        ///
        /// To consume the body without keeping it, pass [`std::io::sink()`] as `writer`.
        ///
        /// `writer` is only ever fed non-empty chunks — a custom `Write` impl
        /// doesn't need to handle a zero-length `buf` in its `write`.
        ///
        /// Returns `Ok(false)` without touching `writer` if there is no body at all.
        /// Returns `Ok(true)` once the full body has been copied into `writer`.
        /// Returns `Err(_)` if called outside both a backend and a client context,
        /// if the body stream itself failed to read, or if `writer` errors (the
        /// `io::Error` is captured and turned into a [`VclError`]). Mirroring
        /// upstream's `V1F_SendReq`, a failure while iterating an already-cached
        /// body is not treated as fatal on its own (only a `writer` error is).
        ///
        /// Side effect (backend context only): if the body isn't already cached,
        /// reading it marks the fetch as non-retryable (`bo.no_retry`), mirroring
        /// `V1F_SendReq` — call `std.cache_req_body()` in `vcl_recv` first if the
        /// backend may need to retry after reading the body.
        pub fn req_body<W: Write>(&mut self, writer: &mut W) -> VclResult<bool> {
            let state = self.req_body_state()?;
            if state == BodyState::None {
                return Ok(false);
            }

            if self.raw.bo.is_null() {
                // client context: no busyobj yet, so none of the backend-only
                // no_retry/doclose/err_code bookkeeping below applies - there's no
                // fetch yet to retry or close. Read the read-once tradeoff warning
                // above before relying on this branch.
                let req = &mut *self
                    .req
                    .as_mut()
                    .ok_or("req.body/bereq.body isn't available in this context")?
                    .raw;
                let mut writer_state = BodyWriterState {
                    writer,
                    error: None,
                };
                let state_ptr: *mut BodyWriterState<W> = &raw mut writer_state;
                let rv = unsafe {
                    ffi::VRB_Iterate(
                        req.wrk,
                        req.vsl.as_mut_ptr(),
                        req,
                        Some(write_body_iterate::<W>),
                        state_ptr.cast::<c_void>(),
                    )
                };
                return resolve_iterate_result(rv, &mut writer_state, "req.body read error");
            }

            let bo = unsafe { self.raw.bo.as_mut() }
                .ok_or("bereq.body isn't available in this context (not a backend fetch)")?;

            let mut writer_state = BodyWriterState {
                writer,
                error: None,
            };
            let state_ptr: *mut BodyWriterState<W> = &raw mut writer_state;

            if state == BodyState::Cached {
                // a previously-cached bereq.body (e.g. via std.cache_req_body(), or a
                // retried fetch) takes priority, mirroring V1F_SendReq. Its return
                // value is deliberately ignored, same as upstream's `(void)ObjIterate(...)`
                // in V1F_SendReq: it conflates "callback stopped iteration" with an
                // internal storage error, and upstream never treats it as fatal here.
                // Untested: a failing cached-storage iteration isn't easily forced
                // from VCL, so this specific claim rests on reading V1F_SendReq, not
                // on a `.vtc` reproduction.
                unsafe {
                    ffi::ObjIterate(
                        bo.wrk,
                        bo.bereq_body,
                        state_ptr.cast::<c_void>(),
                        Some(write_body_iterate::<W>),
                        0,
                    );
                }
                if let Some(e) = writer_state.error.take() {
                    return Err(e.to_string().into());
                }
                Ok(true)
            } else {
                let rv = unsafe {
                    ffi::VRB_Iterate(
                        bo.wrk,
                        bo.vsl.as_mut_ptr(),
                        bo.req,
                        Some(write_body_iterate::<W>),
                        state_ptr.cast::<c_void>(),
                    )
                };

                // bookkeeping mirrored from V1F_SendReq: needed regardless of whether
                // the writer itself failed, since it reflects the now-(partially-)
                // consumed client body stream.
                let req = unsafe { &mut *bo.req };
                unsafe {
                    if req.req_body_status != ffi::BS_CACHED.as_ptr() {
                        bo.no_retry = c"bereq.body not cached".as_ptr();
                    }
                    // Only treat this as an upstream RX-body failure if the *writer*
                    // didn't cause it: mirroring vrb_pull, any early `func()` failure
                    // (including ours, from a `writer` error) also leaves the C side's
                    // `req_body_status` as `BS_ERROR` unless it happened to coincide
                    // with the last chunk read off the wire — so without this guard, a
                    // writer error on a multi-chunk body would incorrectly get flagged
                    // as a client-stream failure (`doclose`/400) here, even though the
                    // writer's own `Err` below already reports it correctly.
                    if writer_state.error.is_none() && req.req_body_status == ffi::BS_ERROR.as_ptr()
                    {
                        req.doclose = sc_to_ptr(StreamClose::RxBody);
                        bo.err_code = 400;
                    }
                }

                resolve_iterate_result(rv, &mut writer_state, "bereq.body (streamed) read error")
            }
        }

        /// Return the VSB used to build the response body, so it can be written
        /// to directly (e.g. via [`Buffer::write`]).
        ///
        /// Valid when called from `vcl_synth` or `vcl_backend_error` — per
        /// `vrt.h`'s comment on `specific` (`synth+error: struct vsb *`), those
        /// are the only two subroutines where Varnish points `ctx.specific` at a
        /// `struct vsb *`: building a synthetic response body (`vcl_synth`) or a
        /// backend error page (`vcl_backend_error`).
        ///
        /// Returns `Err` if called from any other subroutine, or outside of any subroutine (e.g. in
        /// backend callbacks).
        ///
        /// # Panics
        /// Panics if `specific` is null or isn't a VSB even though the
        /// subroutine check passed — that would mean the crate's understanding
        /// of Varnish's contract is wrong, not a recoverable misuse by the caller.
        pub fn response_buffer(&mut self) -> VclResult<Buffer<'_>> {
            // not `self.subroutine()`: it panics when `method` is 0, as in backend callbacks
            match Id::from_bitfield(self.raw.method) {
                Some(Id::Synth | Id::BackendError) => {
                    Ok(Buffer::from_ptr(self.raw.specific.cast::<ffi::vsb>()))
                }
                _ => Err(
                    "ctx.response_buffer() is only available in vcl_synth or vcl_backend_error"
                        .into(),
                ),
            }
        }
    }

    impl Req<'_> {
        /// Return whether this request bypasses the cache lookup and is always treated as a miss.
        ///
        /// Equivalent to `req.hash_always_miss` in VCL.
        pub fn hash_always_miss(&self) -> bool {
            self.raw.hash_always_miss() == 1
        }

        /// Force this request to be treated as a cache miss, skipping any existing cached object.
        ///
        /// Equivalent to setting `req.hash_always_miss` in VCL.
        pub fn set_hash_always_miss(&mut self, val: bool) {
            self.raw.set_hash_always_miss(val.into());
        }

        /// Return whether this request ignores busy (locked) cache objects and fetches from the backend instead of waiting.
        ///
        /// Equivalent to `req.hash_ignore_busy` in VCL.
        pub fn hash_ignore_busy(&self) -> bool {
            self.raw.hash_ignore_busy() == 1
        }

        /// Make this request skip waiting on busy cache objects and go straight to the backend.
        ///
        /// Equivalent to setting `req.hash_ignore_busy` in VCL.
        pub fn set_hash_ignore_busy(&mut self, val: bool) {
            self.raw.set_hash_ignore_busy(val.into());
        }

        /// Return whether this request ignores `Vary` headers during cache lookup.
        ///
        /// Equivalent to `req.hash_ignore_vary` in VCL.
        pub fn hash_ignore_vary(&self) -> bool {
            self.raw.hash_ignore_vary() == 1
        }

        /// Make this request ignore `Vary` headers during cache lookup, collapsing all variants into one cache key.
        ///
        /// Equivalent to setting `req.hash_ignore_vary` in VCL.
        pub fn set_hash_ignore_vary(&mut self, val: bool) {
            self.raw.set_hash_ignore_vary(val.into());
        }
    }

    /// A struct holding both a native [`vrt_ctx`] struct and the space it points to.
    ///
    /// As the name implies, this struct mainly exist to facilitate testing and should probably not be
    /// used elsewhere.
    ///
    /// Only available under `full`: it relies on [`TestWS`], which needs a concrete `struct ws`
    /// layout unavailable under the vrt-only surface.
    #[derive(Debug)]
    pub struct TestCtx {
        vrt_ctx: vrt_ctx,
        test_ws: TestWS,
    }

    impl TestCtx {
        /// Instantiate a [`vrt_ctx`], as well as the workspace (of size `sz`) it links to.
        pub fn new(sz: usize) -> Self {
            Self {
                vrt_ctx: vrt_ctx {
                    magic: VRT_CTX_MAGIC,
                    ..vrt_ctx::default()
                },
                test_ws: TestWS::new(sz),
            }
        }

        /// Return a [`Ctx`] wrapping this test context, for use in unit tests.
        pub fn ctx(&mut self) -> Ctx<'_> {
            // Set here, not in `new()`: moving `self` moves the `ws` struct too
            self.vrt_ctx.ws = self.test_ws.as_ptr();
            Ctx::from_ref(&mut self.vrt_ctx)
        }
    }

    /// Log a message outside of a request context using a VSL tag.
    ///
    /// Useful in event handlers or other places where no [`Ctx`] is available.
    pub fn log(tag: LogTag, msg: impl AsRef<str>) {
        let msg = msg.as_ref();
        unsafe {
            let vxids = ffi::vxids::default();
            ffi::VSL(
                tag,
                vxids,
                c"%.*s".as_ptr(),
                printf_precision(msg.len()),
                msg.as_ptr(),
            );
        }
    }

    #[cfg(test)]
    mod tests {
        use std::ffi::c_void;

        use super::*;

        #[test]
        fn printf_precision_never_negative() {
            assert_eq!(printf_precision(0), 0);
            assert_eq!(printf_precision(5), 5);
            assert_eq!(printf_precision(usize::MAX), c_int::MAX);
        }

        #[test]
        fn ctx_test() {
            let mut test_ctx = TestCtx::new(100);
            test_ctx.ctx();
        }

        #[test]
        fn ctx_of_a_moved_test_ctx_uses_its_workspace() {
            let mut test_ctx = Box::new(TestCtx::new(100));
            let ws = test_ctx.ctx().ws.raw;
            assert_eq!(ws, test_ctx.test_ws.as_ptr());
        }

        #[test]
        fn subroutine_returns_current_method() {
            let mut test_ctx = TestCtx::new(100);
            test_ctx.vrt_ctx.method = Id::Recv.to_bitfield();
            let ctx = test_ctx.ctx();
            assert_eq!(ctx.subroutine(), Id::Recv);
        }

        #[test]
        fn response_buffer_outside_synth_errs() {
            let mut test_ctx = TestCtx::new(100);
            test_ctx.vrt_ctx.method = Id::Recv.to_bitfield();
            let mut ctx = test_ctx.ctx();
            assert_eq!(ctx.subroutine(), Id::Recv);
            assert!(ctx.response_buffer().is_err());
        }

        #[test]
        fn response_buffer_without_subroutine_errs() {
            let mut test_ctx = TestCtx::new(100);
            assert_eq!(test_ctx.vrt_ctx.method, 0);
            assert!(test_ctx.ctx().response_buffer().is_err());
        }

        #[test]
        fn chunk_collector_skips_empty_chunks() {
            let mut chunks: Vec<&[u8]> = Vec::new();
            let priv_ = (&raw mut chunks).cast::<c_void>();
            for (ptr, len) in [
                (std::ptr::null(), 0),
                (b"x".as_ptr().cast::<c_void>(), 0),
                (b"body".as_ptr().cast::<c_void>(), 4),
            ] {
                assert_eq!(unsafe { chunk_collector(priv_, 0, ptr, len) }, 0);
            }
            assert_eq!(chunks, [b"body"]);
        }

        #[test]
        fn response_buffer_in_vcl_synth_ok() {
            let mut test_ctx = TestCtx::new(100);
            test_ctx.vrt_ctx.method = Id::Synth.to_bitfield();
            let mut vsb = unsafe { ffi::VSB_new_auto() };
            test_ctx.vrt_ctx.specific = vsb.cast::<c_void>();

            let mut ctx = test_ctx.ctx();
            let mut buf = ctx
                .response_buffer()
                .expect("response_buffer should succeed in vcl_synth");
            assert_eq!(buf.raw.magic, ffi::VSB_MAGIC);
            buf.write(&"hello").expect("VSB write should succeed");

            unsafe { ffi::VSB_destroy(&raw mut vsb) };
        }
    }
}

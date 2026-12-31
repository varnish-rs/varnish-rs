//! Varnish has the ability to modify the body of object leaving its cache using delivery
//! processors, named `VDP` in the C API, and implemented here using the [`DeliveryProcessor`] trait.
//! Processors are linked together and will read, modify and push data down the delivery pipeline.
//!
//! *Note:* The rust wrapper here is pretty thin and the vmod writer will most probably need to have to
//! deal with the raw Varnish internals.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;

use crate::ffi::{vdp_ctx, vfp_ctx, vfp_entry, vrt_ctx, VdpAction, VfpStatus};
use crate::vcl::ctx::printf_precision;
use crate::vcl::{Ctx, VclError};
use crate::{ffi, validate_vfp_ctx, validate_vfp_entry};

/// The return type for [`DeliveryProcessor::push`]
#[derive(Debug, Copy, Clone)]
pub enum PushResult {
    /// Indicates a failure: delivery stops, the client connection is closed and an `Error`
    /// record naming the processor is logged (only once: an error relayed from
    /// [`DeliveryProcCtx::push`] was already logged by the processor that raised it).
    /// The response headers were already sent, so the client sees a 200 (or whatever
    /// status) with a truncated body, not a 503.
    /// To log your own message instead of the generic one, use [`DeliveryProcCtx::error`].
    Err,
    /// Nothing special, processing should continue
    Ok,
    /// Stop early, without error
    End,
}

/// The return type for [`FetchProcessor::pull`]
#[derive(Debug, Copy, Clone)]
pub enum PullResult {
    /// Indicates a failure: the fetch is failed and a `FetchError` record naming the processor
    /// is logged (only the first error of a fetch is logged, so an error relayed from
    /// [`FetchProcCtx::pull`] keeps its original message). The object is not cached.
    /// Without streaming (`beresp.do_stream = false`) the client gets a 503 from
    /// `vcl_backend_error`; with streaming the response headers may already be sent, so the
    /// client sees the connection close before the end of the body instead.
    /// To log your own message instead of the generic one, use [`FetchProcCtx::error`].
    Err,
    /// Specify how many bytes were written to the buffer, and that the processor is ready for the
    /// next call. A count larger than the buffer fails the fetch.
    Ok(usize),
    /// The processor is done, and returns how many bytes were treated. A count larger than the
    /// buffer fails the fetch.
    End(usize),
}

/// The return type for [`DeliveryProcessor::new`] and [`FetchProcessor::new`]
#[derive(Debug)]
pub enum InitResult<T> {
    /// The processor could not be set up: the fetch (or delivery) fails and the error message
    /// is logged (`FetchError` for a fetch processor, `Error` for a delivery processor). A
    /// failing fetch processor always yields a 503, as nothing was sent to the client yet.
    Err(VclError),
    /// The processor is installed in the pipeline
    Ok(T),
    /// The processor is not needed for this transaction: it is bypassed and the data flows
    /// through untouched. `pull()`/`push()` are never called for it.
    Pass,
}

/// Describes a Varnish Delivery Processor (VDP)
pub trait DeliveryProcessor: Sized {
    /// The name of the processor.
    fn name() -> &'static CStr;
    /// Create a new processor, possibly using knowledge from the pipeline, or from the current
    /// request.
    fn new(vrt_ctx: &mut Ctx, vdp_ctx: &mut DeliveryProcCtx) -> InitResult<Self>;
    /// Handle the data buffer from the previous processor. This function generally uses
    /// [`DeliveryProcCtx::push`] to push data to the next processor.
    fn push(&mut self, ctx: &mut DeliveryProcCtx, act: VdpAction, buf: &[u8]) -> PushResult;
}

pub unsafe extern "C" fn gen_vdp_init<T: DeliveryProcessor>(
    vrt_ctx: *const vrt_ctx,
    ctx_raw: *mut vdp_ctx,
    priv_: *mut *mut c_void,
) -> c_int {
    assert_ne!(priv_, ptr::null_mut());
    assert_eq!(*priv_, ptr::null_mut());
    let mut vdp_ctx = DeliveryProcCtx::from_ptr(ctx_raw);
    let res = T::new(&mut Ctx::from_ptr(vrt_ctx), &mut vdp_ctx);
    // DeliveryProcCtx::error() was called in new(): the message is already logged (first error
    // wins, whatever new() returns). Return -1 even for Ok/Pass, as VDP_Push() would overwrite
    // vdc->retval with our return value (and reset it after a Pass), losing the error. The
    // processor (if any) is dropped, *priv stays NULL.
    if vdp_ctx.raw.retval < 0 {
        return -1;
    }
    match res {
        InitResult::Ok(proc) => {
            *priv_ = Box::into_raw(Box::new(proc)).cast::<c_void>();
            0
        }
        // VDP_Push() stores the negative return in vdc->retval and VCL_StackVDP() fails;
        // cnt_transmit() then logs "Failure to push processors" and closes the connection
        // without sending a response. Only the user's message would be lost, so log it first.
        InitResult::Err(e) => {
            vdp_ctx.error(format!(
                "Delivery filter {} failed to open: {}",
                T::name().to_string_lossy(),
                e.as_str()
            ));
            -1
        }
        // VDP_Push() removes the entry and resets vdc->retval when init returns > 0
        InitResult::Pass => 1,
    }
}

pub unsafe extern "C" fn gen_vdp_fini<T: DeliveryProcessor>(
    _: *mut vdp_ctx,
    priv_: *mut *mut c_void,
) -> c_int {
    if !priv_.is_null() {
        // TODO: remove this work-around once Varnish 9.0 support is dropped.
        // Up to 9.0, VDP_Push() keeps the entry of a processor whose init failed, and
        // VDP_Close() then calls fini with a NULL priv, as new() created no state. Panicking
        // on the assert below would abort the child (we are inside an extern "C" fn).
        // 9.1 removes the entry on failure (vinyl-cache 61f45d674), so fini is never called.
        #[cfg(not(varnishsys_91_vdpinit))]
        if (*priv_).is_null() {
            return 0;
        }
        assert_ne!(*priv_, ptr::null_mut());
        drop(Box::from_raw((*priv_).cast::<T>()));
        *priv_ = ptr::null_mut();
    }

    0
}

pub unsafe extern "C" fn gen_vdp_push<T: DeliveryProcessor>(
    ctx_raw: *mut vdp_ctx,
    act: VdpAction,
    priv_: *mut *mut c_void,
    ptr: *const c_void,
    len: isize,
) -> c_int {
    assert_ne!(priv_, ptr::null_mut());
    assert_ne!(*priv_, ptr::null_mut());
    if !matches!(act, VdpAction::Null | VdpAction::Flush | VdpAction::End) {
        // Unreachable from Varnish (VDP_bytes() asserts the action), but an unknown action
        // must not be reported as a clean early stop.
        DeliveryProcCtx::from_ptr(ctx_raw).error(format!(
            "Delivery filter {}: unexpected action",
            T::name().to_string_lossy()
        ));
        return -1;
    }

    let buf = if ptr.is_null() {
        &[0; 0]
    } else {
        std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize)
    };

    let mut ctx = DeliveryProcCtx::from_ptr(ctx_raw);
    match (*(*priv_).cast::<T>()).push(&mut ctx, act, buf) {
        // VDP_bytes() latches a negative return into vdc->retval and stops the delivery; we
        // only have to log. error() stays silent if a processor further down already failed
        // (and logged), and this one is just relaying it.
        PushResult::Err => {
            ctx.error(format!(
                "Delivery filter {} failed",
                T::name().to_string_lossy()
            ));
            -1
        }
        PushResult::Ok => 0,
        PushResult::End => 1,
    }
}

/// Create a `ffi::vdp` that can be fed to `ffi::VRT_AddFilter`
pub fn new_vdp<T: DeliveryProcessor>() -> ffi::vdp {
    ffi::vdp {
        name: T::name().as_ptr(),
        init: Some(gen_vdp_init::<T>),
        bytes: Some(gen_vdp_push::<T>),
        fini: Some(gen_vdp_fini::<T>),
        priv1: ptr::null(),
        io_init: None,
        io_upgrade: None,
        io_lease: None,
        io_fini: None,
    }
}

/// A thin wrapper around a `*mut ffi::vdp_ctx`
#[derive(Debug)]
pub struct DeliveryProcCtx<'a> {
    pub raw: &'a mut vdp_ctx,
}

impl DeliveryProcCtx<'_> {
    /// Check the pointer validity and returns the rust equivalent.
    ///
    /// # Safety
    ///
    /// The caller is in charge of making sure the structure doesn't outlive the pointer.
    pub(crate) unsafe fn from_ptr(raw: *mut vdp_ctx) -> Self {
        let raw = raw.as_mut().expect("vdp_ctx pointer must not be null");
        assert_eq!(raw.magic, ffi::VDP_CTX_MAGIC);
        Self { raw }
    }

    /// Send buffer down the pipeline
    pub fn push(&mut self, act: VdpAction, buf: &[u8]) -> PushResult {
        match unsafe {
            ffi::VDP_bytes(
                self.raw,
                act,
                buf.as_ptr().cast::<c_void>(),
                buf.len() as isize,
            )
        } {
            r if r < 0 => PushResult::Err,
            0 => PushResult::Ok,
            _ => PushResult::End,
        }
    }

    /// Fail the delivery with a custom message, logged as an `Error` record, and return
    /// [`PushResult::Err`] so that a processor can simply `return ctx.error("...")` from
    /// [`DeliveryProcessor::push`].
    ///
    /// The error is latched in the pipeline (like Varnish's own processors do), so the
    /// delivery is failed even if the returned value is ignored, and the wrapper's generic
    /// `Delivery filter <name> failed` is not logged. Only the first error is logged: if the
    /// delivery already failed (e.g. a lower processor returned an error), the message is dropped.
    ///
    /// Varnish overwrites the pipeline status with the result of [`DeliveryProcessor::new`],
    /// so in `new()` prefer returning `InitResult::Err(msg)`. Calling `error()` there still
    /// fails the delivery, whatever `new()` returns.
    pub fn error(&mut self, msg: impl AsRef<str>) -> PushResult {
        // retval < 0: the delivery already failed and that error was logged (first error wins,
        // like VFP_Error()). A positive retval (clean early end) is overridden by the error.
        if self.raw.retval >= 0 {
            let msg = msg.as_ref();
            unsafe {
                ffi::VSLb(
                    self.raw.vsl,
                    ffi::VslTag::Error,
                    c"%.*s".as_ptr(),
                    printf_precision(msg.len()),
                    msg.as_ptr().cast::<c_char>(),
                );
            }
            // Latch the error like cache_range.c does: VDP_bytes() returns it to every caller
            // from now on, and gen_vdp_push() sees retval < 0 and stays silent.
            self.raw.retval = -1;
        }
        PushResult::Err
    }
}

/// Describes a Varnish Fetch Processor (VFP)
pub trait FetchProcessor: Sized {
    /// The name of the processor.
    fn name() -> &'static CStr;
    /// Create a new processor, possibly using knowledge from the pipeline
    fn new(vrt_ctx: &mut Ctx, vfp_ctx: &mut FetchProcCtx) -> InitResult<Self>;
    /// Write data into `buf`, generally using [`FetchProcCtx::pull`] to collect data from the previous
    /// processor.
    fn pull(&mut self, ctx: &mut FetchProcCtx, buf: &mut [u8]) -> PullResult;
}

unsafe extern "C" fn wrap_vfp_init<T: FetchProcessor>(
    vrt_ctx: *const vrt_ctx,
    ctxp: *mut vfp_ctx,
    vfep: *mut vfp_entry,
) -> VfpStatus {
    let ctx = validate_vfp_ctx(ctxp);
    let vfe = validate_vfp_entry(vfep);
    let res = T::new(
        &mut Ctx::from_ptr(vrt_ctx),
        &mut FetchProcCtx::from_ptr(ctx),
    );
    match res {
        // FetchProcCtx::error() was called in new(): the fetch is already failed and logged.
        // Returning OK/NULL would let it reach vbf_stp_fetchbody() with vfc->failed set, which
        // asserts (child panic). VFP_Open()'s own VFP_Error() is a no-op now. A processor
        // built by Ok() is dropped here.
        InitResult::Ok(_) | InitResult::Pass if ctx.failed != 0 => VfpStatus::Error,
        InitResult::Ok(proc) => {
            vfe.priv1 = Box::into_raw(Box::new(proc)).cast::<c_void>();
            VfpStatus::Ok
        }
        // VFP_Open() would log a generic "Fetch filter <name> failed to open" and fail the
        // fetch; VFP_Error() keeps only the first error, so logging ours first records the
        // user's message.
        InitResult::Err(e) => {
            FetchProcCtx { raw: ctx }.error(format!(
                "Fetch filter {} failed to open: {}",
                T::name().to_string_lossy(),
                e.as_str()
            ));
            VfpStatus::Error
        }
        // VFP_Open() only treats VFP_NULL as "bypass me"; any other non-OK status
        // (VFP_END included) fails the fetch.
        InitResult::Pass => VfpStatus::Null,
    }
}

pub unsafe extern "C" fn wrap_vfp_pull<T: FetchProcessor>(
    ctxp: *mut vfp_ctx,
    vfep: *mut vfp_entry,
    ptr: *mut c_void,
    len: *mut isize,
) -> VfpStatus {
    let ctx = validate_vfp_ctx(ctxp);
    let vfe = validate_vfp_entry(vfep);
    let buf = if ptr.is_null() {
        [0; 0].as_mut()
    } else {
        std::slice::from_raw_parts_mut(ptr.cast::<u8>(), *len as usize)
    };
    // Errors must not leave the buffer size here: esi_gzip parses `*len` bytes even then
    *len = 0;
    let Some(obj) = vfe.priv1.cast::<T>().as_mut() else {
        // Avoid panicking across the FFI boundary if the invariant is violated.
        return VfpStatus::Error;
    };
    let res = obj.pull(&mut FetchProcCtx::from_ptr(ctx), buf);
    match res {
        // FetchProcCtx::error() was called but Ok/End returned: the fetch is failed anyway.
        // Returning VFP_OK with vfc->failed set would hit AZ(vfc->failed) in
        // vbf_stp_fetchbody() and panic the child.
        PullResult::Ok(_) | PullResult::End(_) if ctx.failed != 0 => VfpStatus::Error,
        // Varnish trusts the count: it would assert or read past the buffer
        PullResult::Ok(l) | PullResult::End(l) if l > buf.len() => {
            FetchProcCtx { raw: ctx }.error(format!(
                "Fetch filter {} returned {l} bytes for a buffer of {}",
                T::name().to_string_lossy(),
                buf.len()
            ));
            VfpStatus::Error
        }
        // Returning VFP_ERROR alone only closes this filter; Varnish fails the fetch only when
        // `vfc->failed` is set, which VFP_Error() does. It logs only the first error of a fetch,
        // so an error already reported by a lower processor (relayed via FetchProcCtx::pull)
        // keeps its message.
        PullResult::Err => {
            FetchProcCtx { raw: ctx }.error(format!(
                "Fetch filter {} failed",
                T::name().to_string_lossy()
            ));
            VfpStatus::Error
        }
        PullResult::Ok(l) => {
            *len = l as isize;
            VfpStatus::Ok
        }
        PullResult::End(l) => {
            *len = l as isize;
            VfpStatus::End
        }
    }
}

pub unsafe extern "C" fn wrap_vfp_fini<T: FetchProcessor>(
    ctxp: *mut vfp_ctx,
    vfep: *mut vfp_entry,
) {
    validate_vfp_ctx(ctxp);
    let vfe = validate_vfp_entry(vfep);
    if !vfe.priv1.is_null() {
        let p = ptr::replace(&raw mut vfe.priv1, ptr::null_mut());
        drop(Box::from_raw(p.cast::<T>()));
    }
}

/// Create a `ffi::vfp` that can be fed to `ffi::VRT_AddFilter`
pub fn new_vfp<T: FetchProcessor>() -> ffi::vfp {
    ffi::vfp {
        name: T::name().as_ptr(),
        init: Some(wrap_vfp_init::<T>),
        pull: Some(wrap_vfp_pull::<T>),
        fini: Some(wrap_vfp_fini::<T>),
        priv1: ptr::null(),
    }
}

/// A thin wrapper around a `*mut ffi::vfp_ctx`
#[derive(Debug)]
pub struct FetchProcCtx<'a> {
    pub raw: &'a mut vfp_ctx,
}

impl FetchProcCtx<'_> {
    /// Check the pointer validity and returns the rust equivalent.
    ///
    /// # Safety
    ///
    /// The caller is in charge of making sure the structure doesn't outlive the pointer.
    pub(crate) unsafe fn from_ptr(raw: *mut vfp_ctx) -> Self {
        Self {
            raw: validate_vfp_ctx(raw),
        }
    }

    /// Pull data from the pipeline
    pub fn pull(&mut self, buf: &mut [u8]) -> PullResult {
        let mut len = buf.len() as isize;
        let max_len = len;

        match unsafe { ffi::VFP_Suck(self.raw, buf.as_mut_ptr().cast::<c_void>(), &raw mut len) } {
            VfpStatus::Ok => {
                assert!(len <= max_len);
                assert!(len >= 0);
                PullResult::Ok(len as usize)
            }
            VfpStatus::End => {
                assert!(len <= max_len);
                assert!(len >= 0);
                PullResult::End(len as usize)
            }
            VfpStatus::Error => PullResult::Err,
            VfpStatus::Null => panic!("VFP_Suck() was never supposed to return VFP_NULL!"),
            // In the future, there might be more enum values, so we should ensure it continues
            // to compile, but we do want a warning when developing locally to add the new one.
            #[expect(unreachable_patterns)]
            n => panic!("unknown VfpStatus {n:?}"),
        }
    }

    /// Fail the fetch with a custom message, logged as a `FetchError` record, and return
    /// [`PullResult::Err`] so that a processor can simply `return ctx.error("...")` from
    /// [`FetchProcessor::pull`]. This is the equivalent of C's `return (VFP_Error(vc, "..."))`.
    ///
    /// Only the first error of a fetch is logged: if a lower processor already failed, or
    /// `error()` was already called, the message is dropped, and the wrapper's generic
    /// `Fetch filter <name> failed` is not logged either.
    ///
    /// The fetch is failed even if the returned value is ignored (for example, if `pull()`
    /// then returns `PullResult::Ok`). It can also be called from [`FetchProcessor::new`],
    /// although returning `InitResult::Err(msg)` is the usual way to refuse to start.
    pub fn error(&mut self, msg: impl AsRef<str>) -> PullResult {
        let msg = msg.as_ref();
        // `msg` is not NUL-terminated: `%.*s` with an explicit, clamped length (a negative
        // precision would make printf read past the end). VFP_Error() keeps only the first
        // error of the fetch and sets vfc->failed, which is what makes Varnish fail the fetch.
        unsafe {
            ffi::VFP_Error(
                self.raw,
                c"%.*s".as_ptr(),
                printf_precision(msg.len()),
                msg.as_ptr().cast::<c_char>(),
            );
        }
        PullResult::Err
    }
}

#[derive(Debug)]
pub struct FetchFilters<'c, 'f> {
    ctx: &'c vrt_ctx,
    // The pointer to the box content must be stable.
    // Storing values directly in the vector might be moved when the vector grows.
    #[expect(clippy::vec_box)]
    filters: &'f mut Vec<Box<ffi::vfp>>,
}

impl<'c, 'f> FetchFilters<'c, 'f> {
    #[expect(clippy::vec_box)]
    pub(crate) fn new(ctx: &'c vrt_ctx, filters: &'f mut Vec<Box<ffi::vfp>>) -> Self {
        Self { ctx, filters }
    }

    fn find_position<T: FetchProcessor>(&self) -> Option<usize> {
        let name = T::name().as_ptr();
        self.filters.iter().position(|f| f.name == name)
    }

    /// Register `T`, so that VCL can name it in `beresp.filters`. Call it on `Event::Load` or in
    /// a constructor.
    ///
    /// Returns `false` if this VCL already registered `T`, or a type giving the very same
    /// `name()` pointer, or if Varnish refuses `T` because its name is already used, which fails
    /// the VCL load.
    pub fn register<T: FetchProcessor>(&mut self) -> bool {
        if self.find_position::<T>().is_none() {
            let instance = Box::new(new_vfp::<T>());
            // On failure Varnish has called VRT_fail() and kept no pointer
            let err = unsafe { ffi::VRT_AddFilter(self.ctx, instance.as_ref(), ptr::null()) };
            if !err.is_null() {
                return false;
            }
            self.filters.push(instance);
            true
        } else {
            false
        }
    }

    pub fn unregister<T: FetchProcessor>(&mut self) -> bool {
        if let Some(pos) = self.find_position::<T>() {
            let filter = self.filters.swap_remove(pos);
            unsafe {
                ffi::VRT_RemoveFilter(self.ctx, filter.as_ref(), ptr::null());
            }
            true
        } else {
            false
        }
    }

    pub fn unregister_all(&mut self) {
        for filter in self.filters.drain(..) {
            unsafe { ffi::VRT_RemoveFilter(self.ctx, filter.as_ref(), ptr::null()) }
        }
    }
}

#[derive(Debug)]
pub struct DeliveryFilters<'c, 'f> {
    ctx: &'c vrt_ctx,
    // The pointer to the box content must be stable.
    // Storing values directly in the vector might be moved when the vector grows.
    #[expect(clippy::vec_box)]
    filters: &'f mut Vec<Box<ffi::vdp>>,
}

impl<'c, 'f> DeliveryFilters<'c, 'f> {
    #[expect(clippy::vec_box)]
    pub(crate) fn new(ctx: &'c vrt_ctx, filters: &'f mut Vec<Box<ffi::vdp>>) -> Self {
        Self { ctx, filters }
    }

    fn find_position<T: DeliveryProcessor>(&self) -> Option<usize> {
        let name = T::name().as_ptr();
        self.filters.iter().position(|f| f.name == name)
    }

    /// Register `T`, so that VCL can name it in `resp.filters`. Call it on `Event::Load` or in
    /// a constructor.
    ///
    /// Returns `false` if this VCL already registered `T`, or a type giving the very same
    /// `name()` pointer, or if Varnish refuses `T` because its name is already used, which fails
    /// the VCL load.
    pub fn register<T: DeliveryProcessor>(&mut self) -> bool {
        if self.find_position::<T>().is_none() {
            let instance = Box::new(new_vdp::<T>());
            // On failure Varnish has called VRT_fail() and kept no pointer
            let err = unsafe { ffi::VRT_AddFilter(self.ctx, ptr::null(), instance.as_ref()) };
            if !err.is_null() {
                return false;
            }
            self.filters.push(instance);
            true
        } else {
            false
        }
    }

    pub fn unregister<T: DeliveryProcessor>(&mut self) -> bool {
        if let Some(pos) = self.find_position::<T>() {
            let filter = self.filters.swap_remove(pos);
            unsafe {
                ffi::VRT_RemoveFilter(self.ctx, ptr::null(), filter.as_ref());
            }
            true
        } else {
            false
        }
    }

    pub fn unregister_all(&mut self) {
        for filter in self.filters.drain(..) {
            unsafe { ffi::VRT_RemoveFilter(self.ctx, ptr::null(), filter.as_ref()) }
        }
    }
}

//! Convert Rust types into their VCL_* equivalent, and back
//!
//! # Type conversion
//!
//! The proc macro will generate the wrappers for each user function, relying on
//! the type conversions defined here. The values need to be converted from Varnish's internal types
//! to Rust's types, and vice versa.
//!
//! Most conversions from VCL to Rust are straightforward, using either `From` or `TryFrom` traits.
//! The `IntoVCL` trait take care of converting a Rust type into VCL. It requires a `&mut `[`Workspace`]
//! to possibly store the returned value into the task request. This allows vmod writes to just return
//! easy-to-work-with strings, and let the boilerplate handle the allocation, copy and error handling.
//!
//! If one wants to handle things manually, all `VCL_*` types implement [`IntoVCL`] as a no-op. It
//! can be useful to avoid extra memory allocations by the boilerplate, if that is a worry.
//!
//! Here's a table of the type correspondences:
//!
//! | Rust | direction | VCL |
//! | :--: | :-------: | :-:
//! | `()` | -> | `VCL_VOID` |
//! | `f64`  | <-> | `VCL_REAL` |
//! | `i64`  | <-> | `VCL_INT` |
//! | `bool` | <-> | `VCL_BOOL` |
//! | `std::time::Duration` | <-> | `VCL_DURATION` |
//! | `std::time::SystemTime` | <-> | `VCL_TIME` |
//! | `&str` | <-> | `VCL_STRING` |
//! | `String` | -> | `VCL_STRING` |
//! | `&[u8]` | <- | `VCL_BLOB` |
//! | `Option<CowProbe>` | <-> | `VCL_PROBE` |
//! | `Option<Probe>` | <-> | `VCL_PROBE` |
//! | `Option<std::net::SocketAddr>` | -> | `VCL_IP` |
//! | `Subroutine` | <-> | `VCL_SUB` |
//!
//! For all the other types, which are pointers, you will need to use the native types.
//!
//! *Note:* It is possible to simply return a `VCL_*` type (or a Result<VCL_*, _>), in which case
//! the boilerplate will just skip the conversion.
//!
//! # Result
//!
//! It's possible for a vmod writer to return a bare value, or a `Result<_, E: AsRef<str>>` to
//! potentially abort VCL processing in case the vmod hit an unrecoverable error.
//!
//! If a vmod function returns `Err(msg)`, the boilerplate will log `msg`, mark the current task as
//! failed and will return a default value to the VCL. In turn, the VCL will stop its processing
//! and will create a synthetic error object.

use std::borrow::Cow;
use std::ffi::CStr;
use std::ptr::{null, null_mut};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ffi::{
    http, vtim_dur, vtim_real, VCL_ACL, VCL_BACKEND, VCL_BLOB, VCL_BODY, VCL_BOOL, VCL_DURATION,
    VCL_ENUM, VCL_HEADER, VCL_HTTP, VCL_INT, VCL_IP, VCL_PROBE, VCL_REAL, VCL_REGEX, VCL_STEVEDORE,
    VCL_STRANDS, VCL_STRING, VCL_SUB, VCL_TIME, VCL_VCL,
};
use crate::vcl::{subroutine::Subroutine, Acl, VclError, Workspace};

#[cfg(feature = "full")]
pub(crate) use full::write_ip_to_buf;

/// Convert a Rust type into a VCL one
///
/// It will use the [`Workspace`] to persist the data during the VCL task if necessary
pub trait IntoVCL<T> {
    fn into_vcl(self, ws: &mut Workspace) -> Result<T, VclError>;
}

macro_rules! default_null_ptr {
    ($ident:ident) => {
        default_null_ptr!($ident, null);
    };
    (mut $ident:ident) => {
        default_null_ptr!($ident, null_mut);
    };
    ($ident:ident, $func:ident) => {
        impl Default for $ident {
            fn default() -> Self {
                $ident($func())
            }
        }
    };
}

macro_rules! into_vcl_using_from {
    ($rust_ty:ty, $vcl_ty:ident) => {
        impl IntoVCL<$vcl_ty> for $rust_ty {
            fn into_vcl(self, _: &mut Workspace) -> Result<$vcl_ty, VclError> {
                Ok(self.into())
            }
        }
    };
}

macro_rules! from_rust_to_vcl {
    ($rust_ty:ty, $vcl_ty:ident) => {
        impl From<$rust_ty> for $vcl_ty {
            fn from(b: $rust_ty) -> Self {
                Self(b.into())
            }
        }
    };
}

macro_rules! from_vcl_to_opt_rust {
    ($vcl_ty:ident, $rust_ty:ty) => {
        impl From<$vcl_ty> for Option<$rust_ty> {
            fn from(b: $vcl_ty) -> Self {
                Some(b.into())
            }
        }
    };
}

// VCL_ACL

// this is deceiving: VCL_ACL must never be null, but we may need to return a NULL to the C layer if
// the vmod returns Return<Acl, _>
default_null_ptr!(VCL_ACL);

from_vcl_to_opt_rust!(VCL_ACL, Acl);
impl From<VCL_ACL> for Acl {
    fn from(value: VCL_ACL) -> Acl {
        assert!(!value.0.is_null());
        Acl { raw: value }
    }
}

impl IntoVCL<VCL_ACL> for Acl {
    fn into_vcl(self, _: &mut Workspace) -> Result<VCL_ACL, VclError> {
        unsafe {
            assert!(!self.vcl_ptr().0.is_null());
            Ok(self.vcl_ptr())
        }
    }
}

// VCL_BLOB
default_null_ptr!(VCL_BLOB);
impl From<VCL_BLOB> for &[u8] {
    fn from(value: VCL_BLOB) -> Self {
        if value.0.is_null() {
            return &[];
        }

        unsafe {
            let blob = &*value.0;
            if blob.blob.is_null() || blob.len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(blob.blob.cast::<u8>(), blob.len)
            }
        }
    }
}
from_vcl_to_opt_rust!(VCL_BLOB, &[u8]);

// VCL_BODY
default_null_ptr!(VCL_BODY);

//
// VCL_BOOL
//
into_vcl_using_from!(bool, VCL_BOOL);
from_rust_to_vcl!(bool, VCL_BOOL);
from_vcl_to_opt_rust!(VCL_BOOL, bool);
impl From<VCL_BOOL> for bool {
    fn from(b: VCL_BOOL) -> Self {
        b.0 != 0
    }
}

//
// VCL_DURATION
//
into_vcl_using_from!(Duration, VCL_DURATION);
impl TryFrom<VCL_DURATION> for Option<Duration> {
    type Error = VclError;
    fn try_from(value: VCL_DURATION) -> Result<Self, Self::Error> {
        value.try_into().map(Some)
    }
}
/// Fails if the value is negative or NaN. A value too large for a `Duration`, `+infinity`
/// included, becomes [`Duration::MAX`].
impl TryFrom<VCL_DURATION> for Duration {
    type Error = VclError;
    fn try_from(value: VCL_DURATION) -> Result<Self, Self::Error> {
        value.0.try_into()
    }
}
impl From<Duration> for VCL_DURATION {
    fn from(value: Duration) -> Self {
        Self(value.into())
    }
}

//
// vtim_dur -- this is a sub-structure of VCL_DURATION, equal to f64
//
/// Same rules as for a [`VCL_DURATION`]
impl TryFrom<vtim_dur> for Duration {
    type Error = VclError;
    fn try_from(value: vtim_dur) -> Result<Self, Self::Error> {
        let secs = value.0;
        // Both are legal in VCL: `-1s`, `0s / 0.0`
        if secs < 0.0 || secs.is_nan() {
            return Err(VclError::new(format!(
                "duration can't be negative or NaN, got {secs}"
            )));
        }
        // the only error left is an overflow, +infinity included
        Ok(Self::try_from_secs_f64(secs).unwrap_or(Self::MAX))
    }
}
impl From<Duration> for vtim_dur {
    fn from(value: Duration) -> Self {
        Self(value.as_secs_f64())
    }
}

// VCL_ENUM
default_null_ptr!(VCL_ENUM);
// VCL_HEADER
default_null_ptr!(VCL_HEADER);
// VCL_HTTP
default_null_ptr!(mut VCL_HTTP);
impl From<*mut http> for VCL_HTTP {
    // This is needed because pre-v7 vrt_ctx used http instead of VCL_HTTP
    fn from(value: *mut http) -> Self {
        Self(value)
    }
}

//
// VCL_INT
//
into_vcl_using_from!(i64, VCL_INT);
from_rust_to_vcl!(i64, VCL_INT);
from_vcl_to_opt_rust!(VCL_INT, i64);
impl From<VCL_INT> for i64 {
    fn from(b: VCL_INT) -> Self {
        b.0
    }
}

// VCL_IP
default_null_ptr!(VCL_IP);

// VCL_PROBE
default_null_ptr!(VCL_PROBE);

//
// VCL_REAL
//
into_vcl_using_from!(f64, VCL_REAL);
from_rust_to_vcl!(f64, VCL_REAL);
from_vcl_to_opt_rust!(VCL_REAL, f64);
impl From<VCL_REAL> for f64 {
    fn from(b: VCL_REAL) -> Self {
        b.0
    }
}

//
// VCL_STRING
//
default_null_ptr!(VCL_STRING);
impl IntoVCL<VCL_STRING> for &str {
    fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_STRING, VclError> {
        Ok(VCL_STRING(ws.copy_bytes_with_null(self.as_bytes())?.b))
    }
}
impl IntoVCL<VCL_STRING> for &CStr {
    fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_STRING, VclError> {
        ws.copy_cstr(self)
    }
}
impl IntoVCL<VCL_STRING> for &Cow<'_, str> {
    fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_STRING, VclError> {
        Ok(VCL_STRING(ws.copy_bytes_with_null(self.as_bytes())?.b))
    }
}
impl IntoVCL<VCL_STRING> for String {
    fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_STRING, VclError> {
        self.as_str().into_vcl(ws)
    }
}
impl<T: IntoVCL<VCL_STRING>> IntoVCL<VCL_STRING> for Option<T> {
    fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_STRING, VclError> {
        match self {
            None => Ok(VCL_STRING(null())),
            Some(t) => t.into_vcl(ws),
        }
    }
}
impl From<VCL_STRING> for Option<&CStr> {
    fn from(value: VCL_STRING) -> Self {
        if value.0.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(value.0) })
        }
    }
}
impl From<VCL_STRING> for &CStr {
    fn from(value: VCL_STRING) -> Self {
        // Treat a null pointer as an empty string
        <Option<&CStr>>::from(value).unwrap_or_default()
    }
}
impl TryFrom<VCL_STRING> for Option<&str> {
    type Error = VclError;
    fn try_from(value: VCL_STRING) -> Result<Self, Self::Error> {
        Ok(<Option<&CStr>>::from(value).map(CStr::to_str).transpose()?)
    }
}
impl<'a> TryFrom<VCL_STRING> for &'a str {
    type Error = VclError;
    fn try_from(value: VCL_STRING) -> Result<Self, Self::Error> {
        Ok(<Option<&'a str>>::try_from(value)?.unwrap_or(""))
    }
}

// VCL_STEVEDORE
default_null_ptr!(VCL_STEVEDORE);
// VCL_STRANDS
default_null_ptr!(VCL_STRANDS);

//
// VCL_TIME
//
impl TryFrom<VCL_TIME> for Option<SystemTime> {
    type Error = VclError;
    fn try_from(value: VCL_TIME) -> Result<Self, Self::Error> {
        value.try_into().map(Some)
    }
}
/// Fails if the value is NaN, infinite or out of range for a `SystemTime`. Times before 1970 are
/// valid.
impl TryFrom<VCL_TIME> for SystemTime {
    type Error = VclError;
    fn try_from(value: VCL_TIME) -> Result<Self, Self::Error> {
        // seconds are stored in `VCL_TIME(vtim_real(f64))`
        let secs = value.0 .0;
        // an error for NaN and infinity too
        Duration::try_from_secs_f64(secs.abs())
            .ok()
            .and_then(|dur| {
                if secs < 0.0 {
                    UNIX_EPOCH.checked_sub(dur)
                } else {
                    UNIX_EPOCH.checked_add(dur)
                }
            })
            .ok_or_else(|| VclError::new(format!("time can't be NaN or out of range, got {secs}")))
    }
}

impl IntoVCL<VCL_TIME> for SystemTime {
    fn into_vcl(self, _: &mut Workspace) -> Result<VCL_TIME, VclError> {
        self.try_into()
    }
}

impl TryFrom<SystemTime> for VCL_TIME {
    type Error = VclError;

    fn try_from(value: SystemTime) -> Result<Self, Self::Error> {
        Ok(VCL_TIME(vtim_real(
            value
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_err(|e| VclError::new(e.to_string()))?
                .as_secs_f64(),
        )))
    }
}

// VCL_VCL
default_null_ptr!(mut VCL_VCL);

// VCL_BACKEND
default_null_ptr!(VCL_BACKEND);

// VCL_SUB
default_null_ptr!(VCL_SUB);
impl From<VCL_SUB> for Subroutine {
    fn from(value: VCL_SUB) -> Self {
        assert!(!value.0.is_null(), "VCL_SUB must not be null");
        Subroutine(value)
    }
}

impl IntoVCL<VCL_SUB> for Subroutine {
    fn into_vcl(self, _: &mut Workspace) -> Result<VCL_SUB, VclError> {
        Ok(self.vcl_ptr())
    }
}

default_null_ptr!(VCL_REGEX);

// Everything below needs vsa.h/backend/probe APIs that don't exist under the vrt-only surface
// (or, for the IP write direction, don't exist anywhere in vrt.h at all — see the note on
// `write_ip_to_ptr`). Grouped into one module so the `full` gate isn't repeated on every item.
#[cfg(feature = "full")]
mod full {
    use std::ffi::c_void;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::num::NonZeroUsize;
    use std::ptr;

    use crate::ffi::{
        sa_family_t, vsa_suckaddr_len, VSA_BuildFAP, VSA_GetPtr, VSA_Port, PF_INET, PF_INET6,
        VCL_BACKEND, VCL_IP, VCL_PROBE,
    };
    use crate::vcl::{
        from_vcl_probe, into_vcl_probe, BackendRef, CowProbe, Probe, VclError, Workspace,
    };

    use super::IntoVCL;

    // `VSA_GetPtr`/`VSA_Port` are vsa.h-only. vrt.h has `VRT_VSA_GetPtr` to read the address
    // bytes, but it needs a ctx (`From` has none) and there is no vrt.h port accessor.
    impl From<VCL_IP> for Option<SocketAddr> {
        fn from(value: VCL_IP) -> Self {
            let value = value.0;
            if value.is_null() {
                return None;
            }
            unsafe {
                let mut ptr = ptr::null();
                let fam = VSA_GetPtr(value, &raw mut ptr) as u32;
                let port = VSA_Port(value) as u16;

                match fam {
                    PF_INET => {
                        let buf: &[u8; 4] = std::slice::from_raw_parts(ptr.cast::<u8>(), 4)
                            .try_into()
                            .expect("IPv4 address bytes slice must always be 4 bytes");
                        Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(*buf)), port))
                    }
                    PF_INET6 => {
                        let buf: &[u8; 16] = std::slice::from_raw_parts(ptr.cast::<u8>(), 16)
                            .try_into()
                            .expect("IPv6 address bytes slice must always be 16 bytes");
                        Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(*buf)), port))
                    }
                    _ => None,
                }
            }
        }
    }

    // Probe conversions are tied to the (full-only) backend/probe subsystem.
    impl IntoVCL<VCL_PROBE> for CowProbe<'_> {
        fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_PROBE, VclError> {
            into_vcl_probe(self, ws)
        }
    }
    impl IntoVCL<VCL_PROBE> for Probe {
        fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_PROBE, VclError> {
            into_vcl_probe(self, ws)
        }
    }
    /// Fails if the timeout or the interval is negative or NaN
    impl TryFrom<VCL_PROBE> for Option<CowProbe<'_>> {
        type Error = VclError;
        fn try_from(value: VCL_PROBE) -> Result<Self, Self::Error> {
            from_vcl_probe(value)
        }
    }
    /// Fails if the timeout or the interval is negative or NaN
    impl TryFrom<VCL_PROBE> for Option<Probe> {
        type Error = VclError;
        fn try_from(value: VCL_PROBE) -> Result<Self, Self::Error> {
            from_vcl_probe(value)
        }
    }

    impl IntoVCL<VCL_BACKEND> for BackendRef {
        fn into_vcl(self, _: &mut Workspace) -> Result<VCL_BACKEND, VclError> {
            unsafe { Ok(self.vcl_ptr()) }
        }
    }

    impl IntoVCL<VCL_BACKEND> for Option<BackendRef> {
        fn into_vcl(self, _: &mut Workspace) -> Result<VCL_BACKEND, VclError> {
            unsafe { Ok(self.map_or(VCL_BACKEND(ptr::null()), |b: BackendRef| b.vcl_ptr())) }
        }
    }

    impl From<VCL_BACKEND> for Option<BackendRef> {
        fn from(value: VCL_BACKEND) -> Self {
            unsafe { BackendRef::new(value) }
        }
    }

    // No vrt.h-native way exists to construct a `VCL_IP` from raw bytes (only read-accessors
    // like `VRT_VSA_GetPtr` on an *existing* `VCL_IP`) — this is an upstream API gap, not
    // fixable here.
    unsafe fn write_ip_to_ptr(ip: SocketAddr, p: *mut c_void) {
        match ip {
            SocketAddr::V4(sa) => {
                assert!(!VSA_BuildFAP(
                    p,
                    PF_INET as sa_family_t,
                    sa.ip().octets().as_slice().as_ptr().cast::<c_void>(),
                    4,
                    ptr::from_ref::<u16>(&sa.port().to_be()).cast::<c_void>(),
                    2
                )
                .is_null());
            }
            SocketAddr::V6(sa) => {
                assert!(!VSA_BuildFAP(
                    p,
                    PF_INET6 as sa_family_t,
                    sa.ip().octets().as_slice().as_ptr().cast::<c_void>(),
                    16,
                    ptr::from_ref::<u16>(&sa.port().to_be()).cast::<c_void>(),
                    2
                )
                .is_null());
            }
        }
    }

    pub(crate) unsafe fn write_ip_to_buf(ip: SocketAddr, buf: &mut [u8]) {
        assert_eq!(buf.len(), vsa_suckaddr_len);
        write_ip_to_ptr(ip, buf.as_mut_ptr().cast::<c_void>());
    }

    impl IntoVCL<VCL_IP> for SocketAddr {
        fn into_vcl(self, ws: &mut Workspace) -> Result<VCL_IP, VclError> {
            unsafe {
                // We cannot use sizeof::<suckaddr>() because suckaddr is a zero-sized
                // struct from Rust's perspective
                let size =
                    NonZeroUsize::new(vsa_suckaddr_len).expect("vsa_suckaddr_len must be non-zero");
                let p = ws.alloc(size);
                if p.is_null() {
                    Err(VclError::WsOutOfMemory(size))?;
                }

                let buf = std::slice::from_raw_parts_mut(p.cast::<u8>(), vsa_suckaddr_len);
                write_ip_to_buf(self, buf);

                Ok(VCL_IP(p.cast()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_from_vcl() {
        let dur =
            |secs| Duration::try_from(VCL_DURATION(vtim_dur(secs))).map_err(|e| e.to_string());

        assert_eq!(dur(1.5), Ok(Duration::from_millis(1500)));
        assert_eq!(dur(0.0), Ok(Duration::ZERO));
        assert_eq!(dur(-0.0), Ok(Duration::ZERO));
        assert_eq!(dur(f64::MAX), Ok(Duration::MAX));
        assert_eq!(dur(f64::INFINITY), Ok(Duration::MAX));
    }

    #[test]
    fn negative_or_nan_duration_from_vcl_is_an_error() {
        let dur =
            |secs| Duration::try_from(VCL_DURATION(vtim_dur(secs))).map_err(|e| e.to_string());
        let err = |secs| Err(format!("duration can't be negative or NaN, got {secs}"));

        assert_eq!(dur(-1.0), err("-1"));
        assert_eq!(dur(f64::NEG_INFINITY), err("-inf"));
        assert_eq!(dur(f64::NAN), err("NaN"));
    }

    #[test]
    fn optional_duration_from_vcl() {
        let dur = |secs| {
            <Option<Duration>>::try_from(VCL_DURATION(vtim_dur(secs))).map_err(|e| e.to_string())
        };

        assert_eq!(dur(1.5), Ok(Some(Duration::from_millis(1500))));
        // an error, not `None`, which means that the argument was left out
        assert!(dur(-1.0).is_err());
    }

    #[test]
    fn time_from_vcl() {
        let time =
            |secs| SystemTime::try_from(VCL_TIME(vtim_real(secs))).map_err(|e| e.to_string());

        assert_eq!(time(0.0), Ok(UNIX_EPOCH));
        assert_eq!(time(1.5), Ok(UNIX_EPOCH + Duration::from_millis(1500)));
        assert_eq!(time(-1.5), Ok(UNIX_EPOCH - Duration::from_millis(1500)));
    }

    #[test]
    fn nan_or_out_of_range_time_from_vcl_is_an_error() {
        let time =
            |secs| SystemTime::try_from(VCL_TIME(vtim_real(secs))).map_err(|e| e.to_string());
        let err = |secs| Err(format!("time can't be NaN or out of range, got {secs}"));

        assert_eq!(time(f64::NAN), err("NaN"));
        assert_eq!(time(f64::INFINITY), err("inf"));
        assert_eq!(time(f64::NEG_INFINITY), err("-inf"));
        // too large for a `SystemTime`, but not for the `Duration` since 1970
        assert_eq!(time(1e19), err("10000000000000000000"));
        assert_eq!(time(-1e19), err("-10000000000000000000"));
    }
}

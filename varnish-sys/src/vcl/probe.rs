//! Health check probe definitions for Varnish backends
//!
//! A [`Probe`] describes how Varnish should actively check whether a backend is healthy.
//! It is passed to Varnish when constructing a backend, and Varnish will periodically send
//! the probe request and evaluate the response against the configured thresholds.
//!
//! Use [`Request::Url`] for a simple HTTP GET probe, or [`Request::Text`] to send a raw
//! request string (useful for non-HTTP protocols or custom verbs).
//!
//! [`CowProbe`] is a borrowed variant that avoids allocation when converting from VCL types.

use std::borrow::Cow;
use std::ffi::{c_char, c_uint, CStr};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ffi::{vrt_backend_probe, VCL_PROBE, VRT_BACKEND_PROBE_MAGIC};
use crate::vcl::{IntoVCL, VclError, Workspace};

/// The request sent by Varnish to check backend health.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum Request<T> {
    /// Send an HTTP `GET` request to this URL path (e.g. `"/health"`).
    ///
    /// A VCL probe that sets neither `.url` nor `.request` is read as `Url("/")`, which is
    /// what Varnish sends for it.
    Url(T),
    /// Send a raw request string verbatim (e.g. a full HTTP request or a custom protocol message).
    Text(T),
}

/// A backend health check probe definition.
///
/// Describes how frequently Varnish polls a backend and what constitutes a healthy response.
/// Pass this to the backend constructor; Varnish owns the actual probing loop.
///
/// Apart from the request, a probe coming from VCL is passed through as is: fields left out
/// of the VCL definition hold the "unset" values documented on each field, not the defaults
/// Varnish substitutes for them when it starts probing.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Probe<T = String> {
    /// The request to send on each probe attempt.
    pub request: Request<T>,
    /// How long to wait for a response before considering the probe failed.
    /// Zero means unset: Varnish uses 2 seconds.
    pub timeout: Duration,
    /// How often to send probe requests. Zero means unset: Varnish uses 5 seconds.
    pub interval: Duration,
    /// The HTTP status code considered healthy. `0` means unset: Varnish expects `200`.
    pub exp_status: c_uint,
    /// Number of most recent probes to consider when evaluating health (sliding window size).
    /// `0` means unset: Varnish uses 8.
    pub window: c_uint,
    /// Minimum number of successful probes within [`window`](Self::window) to consider the backend healthy.
    /// `0` means unset: Varnish uses 3.
    pub threshold: c_uint,
    /// Number of probes that are assumed successful when the backend starts up.
    /// [`c_uint::MAX`] means unset: Varnish uses one less than [`threshold`](Self::threshold).
    /// Varnish caps this at the threshold.
    pub initial: c_uint,
}

/// A [`Probe`] that borrows its request string to avoid allocation when converting from VCL.
pub type CowProbe<'a> = Probe<Cow<'a, str>>;

impl CowProbe<'_> {
    /// Convert this borrowed probe into an owned [`Probe<String>`].
    pub fn to_owned(&self) -> Probe {
        Probe {
            request: match &self.request {
                Request::Url(cow) => Request::Url(cow.to_string()),
                Request::Text(cow) => Request::Text(cow.to_string()),
            },
            timeout: self.timeout,
            interval: self.interval,
            exp_status: self.exp_status,
            window: self.window,
            threshold: self.threshold,
            initial: self.initial,
        }
    }
}

/// Helper to convert a probe into a VCL object
pub(crate) fn into_vcl_probe<T: AsRef<str>>(
    src: Probe<T>,
    ws: &mut Workspace,
) -> Result<VCL_PROBE, VclError> {
    let probe = ws.copy_value(vrt_backend_probe {
        magic: VRT_BACKEND_PROBE_MAGIC,
        timeout: src.timeout.into(),
        interval: src.interval.into(),
        exp_status: src.exp_status,
        window: src.window,
        threshold: src.threshold,
        initial: src.initial,
        ..Default::default()
    })?;

    match src.request {
        Request::Url(s) => {
            probe.url = s.as_ref().into_vcl(ws)?.0;
        }
        Request::Text(s) => {
            probe.request = s.as_ref().into_vcl(ws)?.0;
        }
    }

    Ok(VCL_PROBE(probe))
}

/// Helper to convert a VCL probe into a Rust probe wrapper
pub(crate) fn from_vcl_probe<'a, T: From<Cow<'a, str>>>(
    value: VCL_PROBE,
) -> Result<Option<Probe<T>>, VclError> {
    let Some(pr) = (unsafe { value.0.as_ref() }) else {
        return Ok(None);
    };
    // Follow the native prober: `.request` wins over `.url`, and a probe
    // with neither, which is legal VCL, is a GET of "/".
    Ok(Some(Probe {
        request: if !pr.request.is_null() {
            Request::Text(from_str(pr.request).into())
        } else if !pr.url.is_null() {
            Request::Url(from_str(pr.url).into())
        } else {
            Request::Url(Cow::Borrowed("/").into())
        },
        timeout: pr.timeout.try_into()?,
        interval: pr.interval.try_into()?,
        exp_status: pr.exp_status,
        window: pr.window,
        threshold: pr.threshold,
        initial: pr.initial,
    }))
}

/// Helper function to convert a C string into a Rust string
fn from_str<'a>(value: *const c_char) -> Cow<'a, str> {
    if value.is_null() {
        Cow::Borrowed("")
    } else {
        // FIXME: this should NOT be lossy IMO
        unsafe { CStr::from_ptr(value).to_string_lossy() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::vtim_dur;
    use crate::vcl::TestWS;

    #[test]
    fn probe_round_trips_through_vcl() {
        let mut test_ws = TestWS::new(256);
        let mut ws = test_ws.workspace();
        let probe = Probe {
            request: Request::Url("/health"),
            timeout: Duration::from_secs(1),
            interval: Duration::from_secs(2),
            exp_status: 204,
            window: 6,
            threshold: 4,
            initial: 3,
        };
        let back: CowProbe<'_> = from_vcl_probe(into_vcl_probe(probe, &mut ws).unwrap())
            .unwrap()
            .unwrap();
        assert!(matches!(back.request, Request::Url(ref url) if url == "/health"));
        assert_eq!(back.timeout, Duration::from_secs(1));
        assert_eq!(back.interval, Duration::from_secs(2));
        assert_eq!(back.exp_status, 204);
        assert_eq!(back.window, 6);
        assert_eq!(back.threshold, 4);
        assert_eq!(back.initial, 3);
    }

    #[test]
    fn probe_without_url_or_request_is_get_root() {
        let pr = vrt_backend_probe {
            magic: VRT_BACKEND_PROBE_MAGIC,
            ..Default::default()
        };
        let back: CowProbe<'_> = from_vcl_probe(VCL_PROBE(&raw const pr))
            .unwrap()
            .expect("probe must not be null");
        match back.request {
            Request::Url(url) => assert_eq!(url, "/"),
            Request::Text(text) => panic!("expected a URL probe, got text {text:?}"),
        }
    }

    #[test]
    fn probe_with_negative_or_nan_duration_is_an_error() {
        let is_err = |timeout, interval| {
            let pr = vrt_backend_probe {
                magic: VRT_BACKEND_PROBE_MAGIC,
                timeout: vtim_dur(timeout),
                interval: vtim_dur(interval),
                ..Default::default()
            };
            let owned = <Option<Probe>>::try_from(VCL_PROBE(&raw const pr)).is_err();
            let cow = <Option<CowProbe<'_>>>::try_from(VCL_PROBE(&raw const pr)).is_err();
            assert_eq!(owned, cow);
            owned
        };

        assert!(!is_err(1.0, 2.0));
        assert!(is_err(-1.0, 2.0));
        assert!(is_err(1.0, -2.0));
        assert!(is_err(f64::NAN, 2.0));
        assert!(is_err(1.0, f64::NAN));
    }
}

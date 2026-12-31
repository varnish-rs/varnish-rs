use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString, NulError};
use std::marker::PhantomData;
use std::path::Path;
use std::ptr;
use std::time::Duration;

use varnish_sys::ffi;
use varnish_sys::vcl::{VclError, VclResult};

/// The VSC (Varnish Shared Counter) is a way for outside programs to access Varnish statistics in a
/// non-blocking way. The main way to access those counters traditionally is with `varnishstat`,
/// but the API is generic and allows you to track, filter and read any counter that `varnishd`
/// (and vmods) are exposing.
///
/// ```rust,no_run
/// use varnish::MetricsReaderBuilder;
/// fn main() {
///
///     let mut reader = MetricsReaderBuilder::new().build().unwrap_or_else(|e| {
///         eprintln!("Error: {e}");
///         std::process::exit(1);
///     });
///
///     reader.update();
///
///     for stat in reader.stats().values() {
///         println!("{}: {}", stat.name, stat.get_raw_value());
///     }
/// }
/// ```
#[derive(Debug)]
pub struct MetricsReader<'a> {
    vsm: *mut ffi::vsm,
    vsc: *mut ffi::vsc,
    internal: Box<MetricsReaderImpl<'a>>,
}

#[derive(Debug, Default)]
struct MetricsReaderImpl<'a> {
    points: HashMap<usize, Metric<'a>>,
    added: Vec<usize>,
    deleted: Vec<usize>,
}

/// Initialize and configure a [`MetricsReader`] but do not attach it to a running `varnishd` instance
pub struct MetricsReaderBuilder<'a> {
    vsm: *mut ffi::vsm,
    vsc: *mut ffi::vsc,
    phantom: PhantomData<&'a ()>,
}

impl<'a> MetricsReaderBuilder<'a> {
    /// Create a new `MetricsReaderBuilder`
    #[expect(clippy::new_without_default)] // TODO: consider implementing
    pub fn new() -> Self {
        unsafe {
            let vsm = ffi::VSM_New();
            assert!(!vsm.is_null());
            let vsc = ffi::VSC_New();
            assert!(!vsc.is_null());
            // get raw value, we can always clamp them later
            ffi::VSC_Arg(vsc, 'r' as c_char, ptr::null());
            Self {
                vsm,
                vsc,
                phantom: PhantomData,
            }
        }
    }

    /// Specify where to find the `varnishd` working directory.
    ///
    /// It's usually superfluous to call this function, unless `varnishd` itself was called with
    /// the `-n` argument (in which case, both arguments should match)
    pub fn work_dir(self, dir: &Path) -> Result<Self, NulError> {
        let c_dir = CString::new(dir.to_str().expect("work_dir path must be valid UTF-8"))?;
        let ret = unsafe { ffi::VSM_Arg(self.vsm, 'n' as c_char, c_dir.as_ptr()) };
        assert_eq!(ret, 1);
        Ok(self)
    }

    /// How long to wait when attaching
    ///
    /// When [`MetricsReaderBuilder::build()`] is called, it'll internally call `VSM_Attach`, hoping to find a running
    /// `varnishd` instance. If `None`, the function will not return until it connects, otherwise
    /// it specifies the timeout to use.
    #[must_use]
    pub fn patience(self, t: Option<Duration>) -> Self {
        let arg = CString::new(match t {
            None => "off".to_string(),
            Some(t) => t.as_secs_f64().to_string(),
        })
        .expect("string constructed from f64 cannot contain null bytes");

        // # Safety
        // `arg` is a valid C string that outlives the call
        unsafe {
            // TODO: document why this can fail, and if we should return an error
            // TODO: Document why using `self.vsm` here, and `self.vsc` in the other `VSM_Arg` calls
            let ret = ffi::VSM_Arg(self.vsm, 't' as c_char, arg.as_ptr());
            assert_eq!(ret, 1);
        }

        self
    }

    fn vsc_arg(self, o: char, s: &str) -> Result<Self, NulError> {
        let c_s = CString::new(s)?;
        unsafe {
            let ret = ffi::VSC_Arg(self.vsc, o as c_char, c_s.as_ptr());
            assert_eq!(ret, 1);
        }
        Ok(self)
    }

    /// Provide a globbing pattern of statistics names to include.
    ///
    /// May be called multiple times, interleaved with [`MetricsReaderBuilder::exclude()`], the order matters.
    pub fn include(self, s: &str) -> Result<Self, NulError> {
        self.vsc_arg('I', s)
    }

    /// Provide a globbing pattern of statistics names to exclude.
    ///
    /// May be called multiple times, interleaved with [`MetricsReaderBuilder::include()`], the order matters.
    pub fn exclude(self, s: &str) -> Result<Self, NulError> {
        self.vsc_arg('X', s)
    }

    /// Provide a globbing pattern of statistics names to keep around, protecting them from
    /// exclusion.
    pub fn require(self, s: &str) -> Result<Self, NulError> {
        self.vsc_arg('R', s)
    }

    /// Build the [`MetricsReader`], attaching to a running `varnishd` instance
    pub fn build(mut self) -> VclResult<MetricsReader<'a>> {
        // -1: don't write progress dots while waiting
        let ret = unsafe { ffi::VSM_Attach(self.vsm, -1) };
        if ret != 0 {
            let err = vsm_error(self.vsm);
            unsafe {
                ffi::VSM_ResetError(self.vsm);
            }
            Err(err)
        } else {
            let mut internal = Box::new(MetricsReaderImpl::default());
            unsafe {
                ffi::VSC_State(
                    self.vsc,
                    Some(add_point),
                    Some(del_point),
                    ptr::from_mut::<MetricsReaderImpl>(&mut *internal).cast::<c_void>(),
                );
            }
            let vsm = self.vsm;
            let vsc = self.vsc;
            // nullify so that .drop() doesn't destroy vsm/vsc
            self.vsm = ptr::null_mut();
            self.vsc = ptr::null_mut();
            Ok(MetricsReader { vsm, vsc, internal })
        }
    }
}

fn vsm_error(p: *const ffi::vsm) -> VclError {
    unsafe {
        VclError::new(
            CStr::from_ptr(ffi::VSM_Error(p))
                .to_str()
                .expect("VSM error message must be valid UTF-8")
                .to_string(),
        )
    }
}

impl Drop for MetricsReaderBuilder<'_> {
    fn drop(&mut self) {
        assert!(
            (self.vsc.is_null() && self.vsm.is_null())
                || (!self.vsc.is_null() && !self.vsm.is_null())
        );
        if !self.vsc.is_null() {
            unsafe {
                ffi::VSC_Destroy(&raw mut self.vsc, self.vsm);
                ffi::VSM_Destroy(&raw mut self.vsm);
            }
        }
    }
}

impl Drop for MetricsReader<'_> {
    fn drop(&mut self) {
        unsafe {
            // in this order: `VSC_Destroy()` still needs the vsm, and doesn't free it
            ffi::VSC_Destroy(&raw mut self.vsc, self.vsm);
            ffi::VSM_Destroy(&raw mut self.vsm);
        }
    }
}

/// Kind of data
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Semantics {
    /// Value only goes up (e.g. amount of bytes transferred)
    Counter,
    /// Value can go up and down (e.g. amount of current connections)
    Gauge,
    /// Value is to be read as 64 booleans packed together as a `u64`
    Bitmap,
    /// No information on this value
    Unknown,
}

impl From<c_int> for Semantics {
    fn from(value: c_int) -> Self {
        match char::from_u32(value as u32) {
            Some('c') => Semantics::Counter,
            Some('g') => Semantics::Gauge,
            Some('b') => Semantics::Bitmap,
            _ => Semantics::Unknown,
        }
    }
}

impl From<Semantics> for char {
    fn from(value: Semantics) -> char {
        match value {
            Semantics::Counter => 'c',
            Semantics::Gauge => 'g',
            Semantics::Bitmap => 'b',
            Semantics::Unknown => '?',
        }
    }
}

/// Unit of a value
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum MetricFormat {
    /// No unit
    Integer,
    /// Bytes, for data volumes
    Bytes,
    /// No unit, generally used with [`Semantics::Bitmap`]
    Bitmap,
    /// Time
    Duration,
    /// Unit unknown
    // FIXME: This should contain original value
    Unknown,
}

impl From<c_int> for MetricFormat {
    fn from(value: c_int) -> Self {
        match char::from_u32(value as u32) {
            Some('i') => MetricFormat::Integer,
            Some('B') => MetricFormat::Bytes,
            Some('b') => MetricFormat::Bitmap,
            Some('d') => MetricFormat::Duration,
            _ => MetricFormat::Unknown,
        }
    }
}

impl From<MetricFormat> for char {
    fn from(value: MetricFormat) -> char {
        match value {
            MetricFormat::Integer => 'i',
            MetricFormat::Bytes => 'B',
            MetricFormat::Bitmap => 'b',
            MetricFormat::Duration => 'd',
            MetricFormat::Unknown => '?',
        }
    }
}

/// What the `&str`s of a [`Metric`] point to: the strings of the C point, or a copy of those that
/// aren't valid UTF-8, with the invalid bytes replaced
struct PointText<'a> {
    name: Cow<'a, str>,
    short_desc: Cow<'a, str>,
    long_desc: Cow<'a, str>,
}

unsafe extern "C" fn add_point(ptr: *mut c_void, point: *const ffi::VSC_point) -> *mut c_void {
    // FIXME: handle errors without panic
    let internal = ptr
        .cast::<MetricsReaderImpl>()
        .as_mut()
        .expect("VSC add_point callback priv pointer must not be null");
    let k = point as usize;
    let point = point.as_ref().expect("VSC point pointer must not be null");

    let text = Box::into_raw(Box::new(PointText {
        name: CStr::from_ptr(point.name).to_string_lossy(),
        short_desc: CStr::from_ptr(point.sdesc).to_string_lossy(),
        long_desc: CStr::from_ptr(point.ldesc).to_string_lossy(),
    }));
    let stat = Metric {
        value: point.ptr,
        name: &(*text).name,
        short_desc: &(*text).short_desc,
        long_desc: &(*text).long_desc,
        semantics: point.semantics.into(),
        format: point.format.into(),
    };
    // FIXME: needs to be documented: pointer is used as a key?
    assert_eq!(internal.points.insert(k, stat), None);
    internal.added.push(k);
    // Varnish keeps this in `point.priv_`, for `del_point()` to free
    text.cast::<c_void>()
}

unsafe extern "C" fn del_point(ptr: *mut c_void, point: *const ffi::VSC_point) {
    let internal = ptr
        .cast::<MetricsReaderImpl>()
        .as_mut()
        .expect("VSC del_point callback priv pointer must not be null");
    let k = point as usize;
    assert!(internal.points.contains_key(&k));
    internal.deleted.push(k);
    assert!(internal.points.remove(&k).is_some());
    // nothing borrows it anymore, the `Metric` is gone
    drop(Box::from_raw((*point).priv_.cast::<PointText>()));
}

/// A live statistic
///
/// Describes a live value, with little overhead over the C struct
///
/// Varnish doesn't require its strings to be UTF-8: `U+FFFD` replaces any invalid sequence in
/// `name`, `short_desc` and `long_desc`.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct Metric<'a> {
    value: *const u64,
    pub name: &'a str,
    pub short_desc: &'a str,
    pub long_desc: &'a str,
    pub semantics: Semantics,
    pub format: MetricFormat,
}

impl Metric<'_> {
    /// Retrieve the current value of the statistic, as-is
    pub fn get_raw_value(&self) -> u64 {
        // # Safety
        // the pointer is valid as long as the VSC exist, and
        // MetricsReader::update() isn't called (which uses `&mut self`)
        unsafe { *self.value }
    }

    /// Return a sanitized value of the statistic
    ///
    /// Gauges will fluctuate up and down, with multiple threads operating on them. As a result,
    /// their value can go below 0 and underflow. This function will prevent the value from
    /// wrapping around and just returns 0.
    ///
    /// Only a gauge above `i64::MAX` is turned into 0, like `varnishstat` does. Counters, bitmaps
    /// and values of unknown semantics are returned as is.
    pub fn get_clamped_value(&self) -> u64 {
        // # Safety
        // the pointer is valid as long as VSC exist, and
        // MetricsReader::update() isn't called (which uses `&mut self`)
        let v = unsafe { *self.value };
        if self.semantics == Semantics::Gauge && i64::try_from(v).is_err() {
            0
        } else {
            v
        }
    }
}

impl MetricsReader<'_> {
    /// Return a statistic set
    ///
    /// Names are not necessarily unique, so instead, statistics are tracked using `usize` handle
    /// that can help you track which ones (dis)appeared during a [`MetricsReader::update()`] call.
    ///
    /// The C API guarantees we can access all the `Metric` in the `HashMap`, until the next `update`
    /// call, so the `rust` API mirrors this here.
    pub fn stats(&self) -> &HashMap<usize, Metric<'_>> {
        &self.internal.points
    }

    /// Update the list of `Metric` we have access to
    ///
    /// You must call this function at least once to get access to any data (otherwise you'll just
    /// get an empty `HashMap`).
    ///
    /// The two returned `Vec`s list the added and deleted keys in the `HashMap`, in case you need
    /// to keep track of them at an individual level.
    /// (if a key appears in both `Vec`s, the statistic got replaced).
    pub fn update(&mut self) -> (Vec<usize>, Vec<usize>) {
        unsafe {
            // `VSC_Iter()` only goes through the segments that `VSM_Status()` last found
            ffi::VSM_Status(self.vsm);
            ffi::VSC_Iter(self.vsc, self.vsm, None, ptr::null_mut());
        }
        let added = std::mem::take(&mut self.internal.added);
        let deleted = std::mem::take(&mut self.internal.deleted);
        (added, deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gauges_are_clamped() {
        let value = 1_u64 << 63;
        for (semantics, expected) in [
            (Semantics::Gauge, 0),
            (Semantics::Counter, value),
            (Semantics::Bitmap, value),
            (Semantics::Unknown, value),
        ] {
            let metric = Metric {
                value: &raw const value,
                name: "",
                short_desc: "",
                long_desc: "",
                semantics,
                format: MetricFormat::Unknown,
            };
            assert_eq!(metric.get_clamped_value(), expected, "{semantics:?}");
        }
    }
}

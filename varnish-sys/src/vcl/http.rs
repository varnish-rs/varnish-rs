//! Headers and top line of an HTTP object
//!
//! Depending on the VCL subroutine, the `Ctx` will give access to various [`HttpHeaders`] object which
//! expose the request line (`req`, `req_top` and `bereq`), response line (`resp`, `beresp`) and
//! headers of the objects Varnish is manipulating.
//!
//! `HTTP` implements `IntoIterator` that will expose the headers only (not the `method`, `status`,
//! etc.)
//!
//! **Note:** at this stage, headers are assumed to be utf8, and you will get a panic if it's not
//! the case. Future work needs to sanitize the headers to make this safer to use. It is tracked in
//! this [issue](https://github.com/varnish-rs/varnish-rs/issues/4).

use std::mem::transmute;
use std::num::NonZeroUsize;
use std::ptr::copy_nonoverlapping;
use std::slice::from_raw_parts_mut;

use memchr::memchr;

use crate::ffi;
use crate::ffi::{txt, VslTag};
use crate::vcl::str_or_bytes::StrOrBytes;
use crate::vcl::{VclError, VclResult, Workspace};

// C constants pop up as u32, but header indexing uses u16, redefine
// some stuff to avoid casting all the time
const HDR_FIRST: u16 = ffi::HTTP_HDR_FIRST as u16;
const HDR_METHOD: u16 = ffi::HTTP_HDR_METHOD as u16;
const HDR_PROTO: u16 = ffi::HTTP_HDR_PROTO as u16;
const HDR_REASON: u16 = ffi::HTTP_HDR_REASON as u16;
const HDR_STATUS: u16 = ffi::HTTP_HDR_STATUS as u16;
const HDR_UNSET: u16 = ffi::HTTP_HDR_UNSET as u16;
const HDR_URL: u16 = ffi::HTTP_HDR_URL as u16;

/// HTTP headers of an object, wrapping `HTTP` from Varnish
#[derive(Debug)]
pub struct HttpHeaders<'a> {
    pub raw: &'a mut ffi::http,
}

impl HttpHeaders<'_> {
    /// Wrap a raw pointer into an object we can use.
    pub(crate) fn from_ptr(p: ffi::VCL_HTTP) -> Option<Self> {
        Some(HttpHeaders {
            raw: unsafe { p.0.as_mut()? },
        })
    }

    /// Returns the workspace this HTTP object allocates from.
    // XXX: aliasing warning, it's the same pointer as the one in Ctx
    fn ws(&self) -> Workspace<'_> {
        Workspace::from_ptr(self.raw.ws)
    }

    /// Points the header slot at `idx` to an already allocated header line.
    fn store_header(&mut self, idx: u16, hdr: txt) {
        assert!(idx < self.raw.nhd);
        unsafe {
            let hd = self
                .raw
                .hd
                .offset(idx as isize)
                .as_mut()
                .expect("HTTP header descriptor pointer must not be null");
            *hd = hdr;
            let hdf = self
                .raw
                .hdf
                .offset(idx as isize)
                .as_mut()
                .expect("HTTP header flags pointer must not be null");
            *hdf = 0;
        }
    }

    /// Fails if all header slots are taken.
    ///
    /// Callers check this before writing a header into the workspace, so that a failed
    /// append does not consume workspace memory for the rest of the task.
    fn check_header_slot(&self) -> VclResult<()> {
        assert!(self.raw.nhd <= self.raw.shd);
        if self.raw.nhd == self.raw.shd {
            return Err(c"no more header slot".into());
        }
        Ok(())
    }

    /// Appends an already allocated header line and logs it.
    ///
    /// Callers guarantee a free slot, see [`Self::check_header_slot`].
    fn push_header(&mut self, hdr: txt) {
        assert!(self.raw.nhd < self.raw.shd);
        let idx = self.raw.nhd;
        self.raw.nhd += 1;
        self.store_header(idx, hdr);
        unsafe {
            ffi::VSLbt(
                self.raw.vsl,
                transmute::<u32, VslTag>((self.raw.logtag as u32) + u32::from(HDR_FIRST)),
                *self.raw.hd.add(idx as usize),
            );
        }
    }

    fn change_header<'a>(&mut self, idx: u16, value: impl Into<StrOrBytes<'a>>) -> VclResult<()> {
        let hdr = self.ws().copy_bytes_with_null(value.into())?;
        self.store_header(idx, hdr);
        Ok(())
    }

    /// Appends a `name: value` header, writing it into the Varnish workspace.
    ///
    /// # Errors
    ///
    /// Fails if all header slots are taken, if the workspace is out of memory, or if `name` or
    /// `value` contain a NUL byte, which would truncate the header as seen by the C layers.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use varnish_sys::vcl::{HttpHeaders, VclResult};
    /// # fn example(http: &mut HttpHeaders) -> VclResult<()> {
    /// http.set_header("X-Foo", "bar")?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn set_header(&mut self, name: &str, value: &str) -> VclResult<()> {
        self.check_header_slot()?;
        let hdr = alloc_header_line(&mut self.ws(), name, &[value.as_bytes()])?;
        self.push_header(hdr);
        Ok(())
    }

    /// Remove all headers matching `name` (case-insensitive). No-op if the header is absent.
    pub fn unset_header(&mut self, name: &str) {
        let hdrs = unsafe {
            &from_raw_parts_mut(self.raw.hd, self.raw.nhd as usize)[(HDR_FIRST as usize)..]
        };

        let mut idx_empty = 0;
        for (idx, hd) in hdrs.iter().enumerate() {
            let (n, _) = hd.parse_header().expect("HTTP header must be parseable");
            if name.eq_ignore_ascii_case(n) {
                unsafe {
                    ffi::VSLbt(
                        self.raw.vsl,
                        transmute::<u32, VslTag>(
                            (self.raw.logtag as u32) + u32::from(HDR_UNSET) + u32::from(HDR_METHOD),
                        ),
                        *self.raw.hd.add(HDR_FIRST as usize + idx),
                    );
                }
                continue;
            }
            if idx != idx_empty {
                unsafe {
                    copy_nonoverlapping(
                        self.raw.hd.add(HDR_FIRST as usize + idx),
                        self.raw.hd.add(HDR_FIRST as usize + idx_empty),
                        1,
                    );
                    copy_nonoverlapping(
                        self.raw.hdf.add(HDR_FIRST as usize + idx),
                        self.raw.hdf.add(HDR_FIRST as usize + idx_empty),
                        1,
                    );
                }
            }
            idx_empty += 1;
        }
        self.raw.nhd = HDR_FIRST + idx_empty as u16;
    }

    /// Return header at a specific position
    fn field(&self, idx: u16) -> Option<StrOrBytes<'_>> {
        unsafe {
            if idx >= self.raw.nhd {
                None
            } else {
                self.raw
                    .hd
                    .offset(idx as isize)
                    .as_ref()
                    .expect("HTTP header pointer must not be null")
                    .to_slice()
                    .map(StrOrBytes::from)
            }
        }
    }

    /// Method of an HTTP request, `None` for a response
    pub fn method(&self) -> Option<StrOrBytes<'_>> {
        self.field(HDR_METHOD)
    }

    /// URL of an HTTP request, `None` for a response
    pub fn url(&self) -> Option<StrOrBytes<'_>> {
        self.field(HDR_URL)
    }

    /// Set the URL of this HTTP request.
    ///
    /// This updates the URL (path and query) component of the HTTP request line associated
    /// with this [`HttpHeaders`] object. It is only meaningful for request objects; for responses
    /// the corresponding [`url`](Self::url) accessor will return `None`.
    ///
    /// The new value must fit in the underlying Varnish workspace; otherwise an error is
    /// returned.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// // Change the URL of the current request before it is processed further.
    /// http.set_url("/new/path?foo=bar")?;
    /// assert_eq!(http.url().unwrap().as_str(), "/new/path?foo=bar");
    /// ```
    pub fn set_url(&mut self, value: &str) -> VclResult<()> {
        self.change_header(HDR_URL, value)
    }

    /// Protocol of an object
    ///
    /// It should exist for both requests and responses, but the `Option` is maintained for
    /// consistency.
    pub fn proto(&self) -> Option<StrOrBytes<'_>> {
        self.field(HDR_PROTO)
    }

    /// Set prototype
    pub fn set_proto(&mut self, value: &str) -> VclResult<()> {
        self.raw.protover = match value {
            "HTTP/0.9" => 9,
            "HTTP/1.0" => 10,
            "HTTP/1.1" => 11,
            "HTTP/2.0" => 20,
            _ => 0,
        };
        self.change_header(HDR_PROTO, value)
    }

    /// Response status, `None` for a request
    pub fn status(&self) -> Option<StrOrBytes<'_>> {
        self.field(HDR_STATUS)
    }

    /// Set the response status, it will also set the reason
    pub fn set_status(&mut self, status: u16) {
        unsafe {
            ffi::http_SetStatus(self.raw, status, std::ptr::null());
        }
    }

    /// Response reason, `None` for a request
    pub fn reason(&self) -> Option<StrOrBytes<'_>> {
        self.field(HDR_REASON)
    }

    /// Set reason
    pub fn set_reason(&mut self, value: &str) -> VclResult<()> {
        self.change_header(HDR_REASON, value)
    }

    /// Weaken the `ETag` header if present and not already weak.
    ///
    /// Implements [RFC 2616 §3.11](https://www.rfc-editor.org/rfc/rfc2616#section-3.11) `ETag`
    /// weakening: if the `ETag` header exists and does not already start with `W/`, it is
    /// replaced with `W/<original-value>`.
    pub fn weaken_etag(&mut self) -> VclResult<()> {
        let Some(etag) = self.header("ETag") else {
            return Ok(());
        };
        let value = etag.as_ref();
        if value.starts_with(b"W/") {
            return Ok(());
        }
        // Allocate first: `hdr` holds only raw pointers, so `value`'s borrow of `self` is
        // released before the mutations below.
        let hdr = alloc_header_line(&mut self.ws(), "ETag", &[b"W/", value])?;
        // Unsetting the existing `ETag` frees a slot
        self.unset_header("ETag");
        self.push_header(hdr);
        Ok(())
    }

    /// Returns the value of a header based on its name
    ///
    /// The header names are compared in a case-insensitive manner
    pub fn header(&self, name: &str) -> Option<StrOrBytes<'_>> {
        self.iter()
            .find(|hdr| name.eq_ignore_ascii_case(hdr.0))
            .map(|hdr| hdr.1)
    }

    /// Iterate over `(name, value)` pairs for all headers, excluding the request/status line.
    pub fn iter(&self) -> HttpHeadersIter<'_> {
        HttpHeadersIter {
            http: self,
            cursor: HDR_FIRST as isize,
        }
    }
}

/// Writes `name: <parts...>` into the workspace, returning the header line.
///
/// The line length is known upfront, so this is a single exact-size allocation, with the
/// fragments copied verbatim, bypassing `core::fmt`.
///
/// # Errors
///
/// Fails if `name` or a part contains a NUL byte, which would truncate the header as seen by
/// the C layers, or if the workspace is out of memory. Neither consumes workspace. Running out
/// of memory marks the workspace as overflowed (`WS_Alloc` does it), so the task fails and the
/// `ws_*_overflow` counters account for it.
fn alloc_header_line(ws: &mut Workspace<'_>, name: &str, parts: &[&[u8]]) -> VclResult<txt> {
    const SEP: &[u8] = b": ";

    if memchr(0, name.as_bytes()).is_some() || parts.iter().any(|p| memchr(0, p).is_some()) {
        return Err(VclError::CStr(c"NULL byte found in the header"));
    }
    let len = name.len() + SEP.len() + parts.iter().map(|p| p.len()).sum::<usize>();
    // `+ 1` for the trailing NUL, which also makes the size non-zero
    let size = NonZeroUsize::MIN.saturating_add(len);
    let b = ws.allocate(size)?.as_mut_ptr().cast::<u8>();
    unsafe {
        let mut dst = b;
        for src in [name.as_bytes(), SEP].iter().chain(parts) {
            copy_nonoverlapping(src.as_ptr(), dst, src.len());
            dst = dst.add(src.len());
        }
        dst.write(0);
        Ok(txt {
            b: b.cast(),
            e: dst.cast(),
        })
    }
}

impl<'a> IntoIterator for &'a HttpHeaders<'a> {
    type Item = (&'a str, StrOrBytes<'a>);
    type IntoIter = HttpHeadersIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Iterator over HTTP header `(name, value)` pairs, returned by [`HttpHeaders::iter`].
#[derive(Debug)]
pub struct HttpHeadersIter<'a> {
    http: &'a HttpHeaders<'a>,
    cursor: isize,
}

impl<'a> Iterator for HttpHeadersIter<'a> {
    type Item = (&'a str, StrOrBytes<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let nhd = self.http.raw.nhd;
            if self.cursor >= nhd as isize {
                return None;
            }
            let hd = unsafe {
                self.http
                    .raw
                    .hd
                    .offset(self.cursor)
                    .as_ref()
                    .expect("HTTP header pointer must not be null")
            };
            self.cursor += 1;
            if let Some(hdr) = hd.parse_header() {
                return Some(hdr);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcl::TestWS;

    fn free(ws: &Workspace<'_>) -> isize {
        unsafe { (*ws.raw).e.offset_from((*ws.raw).f) }
    }

    /// The bytes of a header line, plus the byte right after it
    fn line(hdr: txt) -> (&'static [u8], u8) {
        unsafe {
            let len = usize::try_from(hdr.e.offset_from(hdr.b)).expect("e must not precede b");
            (
                std::slice::from_raw_parts(hdr.b.cast::<u8>(), len),
                *hdr.e.cast::<u8>(),
            )
        }
    }

    #[test]
    fn header_line_content() {
        let mut test_ws = TestWS::new(64);
        let mut ws = test_ws.workspace();
        let hdr = alloc_header_line(&mut ws, "ETag", &[b"W/", b"\"abc\""]).expect("line must fit");
        assert_eq!(line(hdr), (b"ETag: W/\"abc\"".as_slice(), 0));
    }

    #[test]
    fn header_line_empty_value() {
        let mut test_ws = TestWS::new(64);
        let mut ws = test_ws.workspace();
        let hdr = alloc_header_line(&mut ws, "X", &[b""]).expect("line must fit");
        assert_eq!(line(hdr), (b"X: ".as_slice(), 0));
    }

    /// An oversized line reports its full size, NUL included, and consumes nothing
    #[test]
    fn header_line_oom() {
        let mut test_ws = TestWS::new(16);
        let mut ws = test_ws.workspace();
        let before = free(&ws);
        let res = alloc_header_line(&mut ws, "x-big", &[&[b'x'; 100]]);
        assert!(matches!(res, Err(VclError::WsOutOfMemory(n)) if n.get() == 108));
        assert_eq!(free(&ws), before);
    }

    /// A NUL byte in the name or in a part fails without consuming workspace
    #[test]
    fn header_line_nul() {
        let mut test_ws = TestWS::new(64);
        let mut ws = test_ws.workspace();
        let before = free(&ws);
        for res in [
            alloc_header_line(&mut ws, "x", &[b"a\0b"]),
            alloc_header_line(&mut ws, "x", &[b"ok", b"a\0"]),
            alloc_header_line(&mut ws, "a\0b", &[b"x"]),
        ] {
            let err = res.expect_err("NUL byte must be rejected");
            assert_eq!(err.as_str(), "NULL byte found in the header");
        }
        assert_eq!(free(&ws), before);
    }
}

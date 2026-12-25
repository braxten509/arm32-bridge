//! `iconv`: texts turned from one character set into another.
//!
//! Used by `super::register`. Uses the host's `iconv` and `crate::loader::symbols`.
//!
//! Apple's names for character sets are the usual ones, but for `UTF-8-MAC` (letters and their
//! accents apart), which is read as plain UTF-8, and names with `//TRANSLIT` or `//IGNORE`, which
//! both sides know.
//!
//! Main parts, in order: host functions, `register`, and opening.

use std::ffi::{CStr, CString};

use libc::c_char;

use crate::loader::symbols::Registry;

extern "C" {
    fn iconv_open(to: *const c_char, from: *const c_char) -> usize;
    fn iconv(
        converter: usize,
        from: *mut *mut c_char,
        from_left: *mut usize,
        to: *mut *mut c_char,
        to_left: *mut usize,
    ) -> usize;
    fn iconv_close(converter: usize) -> i32;
}

pub(super) fn register(registry: &mut Registry) {
    for prefix in ["", "lib"] {
        registry.function(&format!("{prefix}iconv_open"), open as usize);
        registry.function(&format!("{prefix}iconv"), iconv as usize);
        registry.function(&format!("{prefix}iconv_close"), iconv_close as usize);
    }
}

unsafe extern "C" fn open(to: *const c_char, from: *const c_char) -> usize {
    let (to, from) = (host_name(to), host_name(from));
    iconv_open(to.as_ptr(), from.as_ptr())
}

unsafe fn host_name(apple: *const c_char) -> CString {
    let name = CStr::from_ptr(apple).to_string_lossy();
    let name = match name.to_ascii_uppercase().as_str() {
        "UTF-8-MAC" | "UTF8-MAC" | "UTF8" => "UTF-8".into(),
        // An empty name means the locale's own character set.
        "" | "CHAR" if crate::apple_system::extra::is_utf8() => "UTF-8".into(),
        "" | "CHAR" => "US-ASCII".into(),
        _ => name,
    };
    CString::new(name.as_ref()).unwrap_or_default()
}

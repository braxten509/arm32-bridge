//! `h_errno`, the error the old host lookups leave, and its texts (`hstrerror`, `herror`).
//!
//! Used by `super::register`, `super::lookup` and `crate::iphone_32bit::net`. Uses
//! `crate::loader::{symbols, varargs}` and the system's own `h_errno`.
//!
//! Main parts, in order: the error numbers and texts, `register`, noting a failure, and the
//! two text functions.

use std::sync::atomic::{AtomicI32, Ordering};

use crate::loader::symbols::Registry;
use crate::loader::varargs;

/// No such host. All `h_errno` numbers are the same on Darwin, Linux and Android.
const HOST_NOT_FOUND: i32 = 1;
/// By number, from 0 on.
const ERROR_TEXTS: [&std::ffi::CStr; 5] = [
    c"Resolver Error 0 (no error)",
    c"Unknown host",
    c"Host name lookup failure",
    c"Unknown server error",
    c"No address associated with name",
];
const INTERNAL_ERROR_TEXT: &std::ffi::CStr = c"Resolver internal error";
const UNKNOWN_ERROR_TEXT: &std::ffi::CStr = c"Unknown resolver error";

/// The game's `h_errno`: one for all threads, as on iPhone.
static LOOKUP_ERROR: AtomicI32 = AtomicI32::new(0);

extern "C" {
    #[cfg_attr(target_os = "android", link_name = "__get_h_errno")]
    #[cfg_attr(not(target_os = "android"), link_name = "__h_errno_location")]
    fn host_lookup_error() -> *mut i32;
}

pub(super) fn register(registry: &mut Registry) {
    registry.data("h_errno", LOOKUP_ERROR.as_ptr() as usize);
    registry.function("hstrerror", ios_hstrerror as usize);
    registry.function("herror", ios_herror as usize);
}

/// Sets `h_errno` after a lookup answered by this layer found nothing.
pub(super) fn note_not_found() {
    LOOKUP_ERROR.store(HOST_NOT_FOUND, Ordering::Relaxed);
}

/// Sets `h_errno` to the system's own, after a lookup the system did found nothing.
pub(super) fn note_system_error() {
    LOOKUP_ERROR.store(unsafe { *host_lookup_error() }, Ordering::Relaxed);
}

/// The last failed lookup's error.
pub(crate) fn last_lookup_error() -> i32 {
    LOOKUP_ERROR.load(Ordering::Relaxed)
}

extern "C" fn ios_hstrerror(error: i32) -> *const libc::c_char {
    match usize::try_from(error) {
        Err(_) => INTERNAL_ERROR_TEXT,
        Ok(error) => ERROR_TEXTS.get(error).copied().unwrap_or(UNKNOWN_ERROR_TEXT),
    }
    .as_ptr()
}

/// Writes `text: ` (when there is any) and the last lookup error's text to the error output.
unsafe extern "C" fn ios_herror(text: *const libc::c_char) {
    let mut line = varargs::null_terminated_bytes(text).to_vec();
    if !line.is_empty() {
        line.extend_from_slice(b": ");
    }
    line.extend_from_slice(varargs::null_terminated_bytes(ios_hstrerror(last_lookup_error())));
    line.push(b'\n');
    libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len());
}

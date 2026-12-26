//! BSD string, pattern, number-reading and formatted-output functions for 64-bit games.
//!
//! Used by `super::register`. Uses `super::{maskrune, variadic!}`,
//! `crate::apple_system::{extra, threads}` and `crate::loader::{symbols, varargs}`.
//!
//! The only locales here are "C" and UTF-8, which read numbers alike, so the `_l` calls
//! ignore their `locale_t`. Apple's `long double` is a plain 64-bit `double` on arm64.
//!
//! Main parts, in order: flag values, `register`, character and string calls, `fnmatch`,
//! the `_l` number readers, and `snprintf_l` / `vdprintf`.

use crate::loader::symbols::Registry;
use crate::loader::varargs::{self, Args};
use libc::{c_char, c_int};

/// The bits of `maskrune` that hold a digit's value.
const RUNE_DIGIT_VALUE: u64 = 0x0F;
const APPLE_FNM_NOESCAPE: i32 = 0x01;
const APPLE_FNM_PATHNAME: i32 = 0x02;
const APPLE_FNM_PERIOD: i32 = 0x04;
const APPLE_FNM_LEADING_DIRECTORY: i32 = 0x08;
const APPLE_FNM_CASEFOLD: i32 = 0x10;
/// `FNM_LEADING_DIR`, the same on glibc and Bionic (the libc crate leaves it out).
const HOST_FNM_LEADING_DIRECTORY: i32 = 0x08;

extern "C" {
    fn atoll(text: *const c_char) -> i64;
}

super::variadic!(ios_localized_snprintf, 4, ios_localized_snprintf_impl);

pub(super) fn register(registry: &mut Registry) {
    registry.function("atoll", atoll as usize);
    registry.function("digittoint", digit_to_int as usize);
    registry.function("memccpy", libc::memccpy as usize);
    registry.function("strlen", text_length as usize);
    registry.function("strcpy", copy_text as usize);
    registry.function("strdup", duplicate_text as usize);
    registry.function("strndup", libc::strndup as usize);
    registry.function("strnlen", libc::strnlen as usize);
    registry.function("strtok_r", split_tokens as usize);
    registry.function("fnmatch", match_file_name as usize);
    registry.function("strtof", libc::strtof as usize);
    registry.function("strtold", libc::strtod as usize);
    registry.function("strtod_l", read_double as usize);
    registry.function("strtold_l", read_double as usize);
    registry.function("strtof_l", read_float as usize);
    registry.function("snprintf_l", ios_localized_snprintf as usize);
    registry.function("vdprintf", print_to_descriptor as usize);
}

/// `strlen`, for which a missing text is empty.
///
/// An ad service that is skipped answers nothing when a game asks for its version, and games made
/// with Unity copy that answer without a look. On an iPhone this would end the game, so none counts on it.
unsafe extern "C" fn text_length(text: *const c_char) -> usize {
    if text.is_null() {
        return 0;
    }
    libc::strlen(text)
}

/// `strcpy`, for which a missing text is empty, as in `text_length`.
unsafe extern "C" fn copy_text(destination: *mut c_char, source: *const c_char) -> *mut c_char {
    if source.is_null() {
        *destination = 0;
        return destination;
    }
    libc::strcpy(destination, source)
}

/// `strdup`, whose copy of a missing text is missing too, as in `text_length`.
unsafe extern "C" fn duplicate_text(text: *const c_char) -> *mut c_char {
    if text.is_null() {
        return std::ptr::null_mut();
    }
    libc::strdup(text)
}

/// The value of a hexadecimal digit, 0 for anything else.
extern "C" fn digit_to_int(code: i32) -> i32 {
    super::maskrune(code, RUNE_DIGIT_VALUE) as i32
}

/// BSD's `strtok_r`: after the last token `*last` is null (glibc leaves it
/// pointing at the end of the text).
pub(super) unsafe extern "C" fn split_tokens(text: *mut u8, separators: *const c_char, last: *mut *mut u8) -> *mut u8 {
    let separators = varargs::null_terminated_bytes(separators);
    let mut at = if text.is_null() { *last } else { text };
    if at.is_null() {
        return std::ptr::null_mut();
    }
    while *at != 0 && separators.contains(&*at) {
        at = at.add(1);
    }
    if *at == 0 {
        *last = std::ptr::null_mut();
        return std::ptr::null_mut();
    }
    let token = at;
    while *at != 0 && !separators.contains(&*at) {
        at = at.add(1);
    }
    if *at == 0 {
        *last = std::ptr::null_mut();
    } else {
        *at = 0;
        *last = at.add(1);
    }
    token
}

/// `fnmatch` with Apple's flag numbers (unknown bits are ignored, as BSD does).
unsafe extern "C" fn match_file_name(pattern: *const c_char, name: *const c_char, flags: c_int) -> c_int {
    let mut host = 0;
    for (apple, own) in [
        (APPLE_FNM_NOESCAPE, libc::FNM_NOESCAPE),
        (APPLE_FNM_PATHNAME, libc::FNM_PATHNAME),
        (APPLE_FNM_PERIOD, libc::FNM_PERIOD),
        (APPLE_FNM_LEADING_DIRECTORY, HOST_FNM_LEADING_DIRECTORY),
        (APPLE_FNM_CASEFOLD, libc::FNM_CASEFOLD),
    ] {
        if flags & apple != 0 {
            host |= own;
        }
    }
    // `FNM_NOMATCH` is 1 on all three systems.
    crate::apple_system::extra::with_guest_ctype(|| libc::fnmatch(pattern, name, host))
}

unsafe extern "C" fn read_double(text: *const c_char, end: *mut *mut c_char, _locale: usize) -> f64 {
    libc::strtod(text, end)
}

unsafe extern "C" fn read_float(text: *const c_char, end: *mut *mut c_char, _locale: usize) -> f32 {
    libc::strtof(text, end)
}

#[no_mangle]
unsafe extern "C" fn ios_localized_snprintf_impl(
    buffer: *mut c_char,
    size: usize,
    _locale: usize,
    format: *const c_char,
    arguments: *const u64,
) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    varargs::write_bounded(buffer, size, &text)
}

/// `vdprintf`: Apple's `va_list` is a pointer to the 8-byte argument slots.
unsafe extern "C" fn print_to_descriptor(descriptor: c_int, format: *const c_char, arguments: *const u64) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    let mut sent = 0;
    while sent < text.len() {
        let rest = &text[sent..];
        let written =
            crate::apple_system::threads::blocking(|| libc::write(descriptor, rest.as_ptr().cast(), rest.len()));
        if written < 0 {
            return -1;
        }
        sent += written as usize;
    }
    text.len() as i32
}

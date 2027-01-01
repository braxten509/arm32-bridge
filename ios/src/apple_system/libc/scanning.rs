//! `scanf` and its relatives: reading numbers and words out of texts and files.
//!
//! Used by `super::register`. Uses `super::variadic!`, `crate::apple_system::{extra, io}`,
//! `crate::loader::{report, symbols}` and the host's own `scanf` functions.
//!
//! Every extra argument of a `scanf` is a pointer. Apple puts them in 8-byte slots of memory; they
//! are read from there and handed to the host's function in its own way.
//!
//! Main parts, in order: the entry points for `...` arguments, host functions, `register`, the
//! pointers, the format fitted to the host, and the calls.

use libc::c_char;

use super::apple_files::{self, AppleFile};
use crate::apple_system::extra::{with_guest_ctype, with_locale};
use crate::apple_system::io::STDIN_CELL;
use crate::loader::report;
use crate::loader::symbols::Registry;

const SCAN_SLOTS: usize = 32;

super::variadic!(ios_sscanf, 2, ios_sscanf_impl);
super::variadic!(ios_sscanf_in_locale, 3, ios_sscanf_in_locale_impl);
super::variadic!(ios_fscanf, 2, ios_fscanf_impl);
super::variadic!(ios_scanf, 1, ios_scanf_impl);
super::variadic!(ios_swscanf, 2, ios_swscanf_impl);
super::variadic!(ios_fwscanf, 2, ios_fwscanf_impl);
super::variadic!(ios_wscanf, 1, ios_wscanf_impl);

extern "C" {
    #[link_name = "sscanf"]
    fn host_sscanf(text: *const c_char, format: *const c_char, ...) -> i32;
    #[link_name = "fscanf"]
    fn host_fscanf(file: *mut libc::FILE, format: *const c_char, ...) -> i32;
    #[link_name = "swscanf"]
    fn host_swscanf(text: *const i32, format: *const i32, ...) -> i32;
    #[link_name = "fwscanf"]
    fn host_fwscanf(file: *mut libc::FILE, format: *const i32, ...) -> i32;
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sscanf", ios_sscanf as usize);
    registry.function("vsscanf", ios_sscanf_impl as usize);
    registry.function("sscanf_l", ios_sscanf_in_locale as usize);
    registry.function("vsscanf_l", ios_sscanf_in_locale_impl as usize);
    registry.function("fscanf", ios_fscanf as usize);
    registry.function("vfscanf", ios_fscanf_impl as usize);
    registry.function("scanf", ios_scanf as usize);
    registry.function("vscanf", ios_scanf_impl as usize);
    registry.function("swscanf", ios_swscanf as usize);
    registry.function("vswscanf", ios_swscanf_impl as usize);
    registry.function("fwscanf", ios_fwscanf as usize);
    registry.function("vfwscanf", ios_fwscanf_impl as usize);
    registry.function("wscanf", ios_wscanf as usize);
    registry.function("vwscanf", ios_wscanf_impl as usize);
}

/// How many pointers a scanf format takes (`%%` and `%*...` take none).
fn scan_targets(format: impl Iterator<Item = u32>) -> usize {
    let format: Vec<char> = format.map(|unit| char::from_u32(unit).unwrap_or('?')).collect();
    let (mut in_order, mut highest) = (0, 0);
    let mut at = 0;
    while at < format.len() {
        at += 1;
        if format[at - 1] != '%' {
            continue;
        }
        let rest = &format[at..];
        let digits = rest.iter().take_while(|letter| letter.is_ascii_digit()).count();
        match rest.first() {
            Some('%') => {
                at += 1;
                continue;
            }
            Some('*') | None => {}
            // `%2$d` names its place itself.
            Some(_) if digits > 0 && rest.get(digits) == Some(&'$') => {
                let place = rest[..digits].iter().collect::<String>().parse().unwrap_or(usize::MAX);
                highest = highest.max(place);
            }
            Some(_) => in_order += 1,
        }
        // The characters of a set like `%[^%]` are no conversions.
        at += rest
            .iter()
            .take_while(|&&letter| "*$'Imhlqjzt0123456789L".contains(letter))
            .count();
        if format.get(at) == Some(&'[') {
            at += 1;
            at += usize::from(format.get(at) == Some(&'^'));
            at += usize::from(format.get(at) == Some(&']'));
            at += format[at.min(format.len())..]
                .iter()
                .take_while(|&&letter| letter != ']')
                .count();
        }
    }
    highest.max(in_order)
}

unsafe fn scan_pointers(slots: *const u64, needed: usize, what: &str) -> [usize; SCAN_SLOTS] {
    if needed > SCAN_SLOTS {
        crate::log!("STOP: {what} with {needed} targets (up to {SCAN_SLOTS} handled)");
        report::finish(1);
    }
    let mut out = [0usize; SCAN_SLOTS];
    for (i, slot) in out.iter_mut().enumerate().take(needed) {
        *slot = slots.add(i).read_unaligned() as usize;
    }
    out
}

/// A NUL-terminated copy of a scanf format for the host. Apple's `long double` is an 8-byte `double`
/// and the host's is 16 bytes, so a float conversion asking for it (`%Lf`, also `%qf` and `%llf`, which
/// glibc reads the same way) asks for a `double` (`%lf`) instead.
fn host_scan_format<Unit: Copy + Into<u32> + From<u8>>(format: &[Unit]) -> Vec<Unit> {
    let is = |at: usize, set: &[u8]| {
        format
            .get(at)
            .is_some_and(|&unit| set.iter().any(|&byte| unit.into() == u32::from(byte)))
    };
    let skip = |mut at: usize, set: &[u8]| {
        while is(at, set) {
            at += 1;
        }
        at
    };
    let mut out = Vec::with_capacity(format.len() + 1);
    let (mut copied, mut at) = (0, 0);
    while at < format.len() {
        if !is(at, b"%") {
            at += 1;
        } else if is(at + 1, b"%") {
            at += 2;
        } else {
            // `*`, the width, a position (`2$`) and the host's flags come before the length letters.
            let length = skip(at + 1, b"*'Im$0123456789");
            let conversion = skip(length, b"hlLqjzt");
            let long_double = is(length, b"Lq") || (is(length, b"l") && is(length + 1, b"l"));
            if long_double && is(conversion, b"aAeEfFgG") {
                out.extend_from_slice(&format[copied..length]);
                out.push(Unit::from(b'l'));
                copied = conversion;
            }
            at = conversion + 1;
            // A scanset's characters are not conversions; a `]` right at its start is one of them.
            if is(conversion, b"[") {
                at += usize::from(is(at, b"^"));
                at += usize::from(is(at, b"]"));
                while at < format.len() && !is(at, b"]") {
                    at += 1;
                }
                at += 1;
            }
        }
    }
    out.extend_from_slice(&format[copied..]);
    out.push(Unit::from(0));
    out
}

/// Calls a host `scanf` with all the pointers (those past the last conversion are never looked at).
macro_rules! scan {
    ($function:ident, $from:expr, $format:expr, $slots:expr, $name:literal) => {{
        let format = $format;
        let units = format.iter().map(|&unit| u32::from(unit));
        let target = scan_pointers($slots, scan_targets(units), $name);
        let format = host_scan_format(format);
        with_guest_ctype(|| {
            $function(
                $from,
                format.as_ptr().cast(),
                target[0],
                target[1],
                target[2],
                target[3],
                target[4],
                target[5],
                target[6],
                target[7],
                target[8],
                target[9],
                target[10],
                target[11],
                target[12],
                target[13],
                target[14],
                target[15],
                target[16],
                target[17],
                target[18],
                target[19],
                target[20],
                target[21],
                target[22],
                target[23],
                target[24],
                target[25],
                target[26],
                target[27],
                target[28],
                target[29],
                target[30],
                target[31],
            )
        })
    }};
}

/// A wide text up to its end, without the zero.
unsafe fn wide_text<'text>(text: *const i32) -> &'text [u32] {
    let mut length = 0;
    while *text.add(length) != 0 {
        length += 1;
    }
    std::slice::from_raw_parts(text.cast(), length)
}

unsafe fn plain_text<'text>(text: *const c_char) -> &'text [u8] {
    std::ffi::CStr::from_ptr(text).to_bytes()
}

unsafe fn standard_input() -> *mut AppleFile {
    *STDIN_CELL.as_pointer() as *mut AppleFile
}

#[no_mangle]
unsafe extern "C" fn ios_sscanf_impl(text: *const c_char, format: *const c_char, slots: *const u64) -> i32 {
    scan!(host_sscanf, text, plain_text(format), slots, "sscanf")
}

#[no_mangle]
unsafe extern "C" fn ios_sscanf_in_locale_impl(
    text: *const c_char,
    locale: usize,
    format: *const c_char,
    slots: *const u64,
) -> i32 {
    with_locale(locale, || ios_sscanf_impl(text, format, slots))
}

#[no_mangle]
unsafe extern "C" fn ios_fscanf_impl(file: *mut AppleFile, format: *const c_char, slots: *const u64) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        crate::apple_system::set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let result = scan!(host_fscanf, host, plain_text(format), slots, "fscanf");
    apple_files::sync_end_and_error(file, host);
    result
}

#[no_mangle]
unsafe extern "C" fn ios_scanf_impl(format: *const c_char, slots: *const u64) -> i32 {
    ios_fscanf_impl(standard_input(), format, slots)
}

#[no_mangle]
unsafe extern "C" fn ios_swscanf_impl(text: *const i32, format: *const i32, slots: *const u64) -> i32 {
    scan!(host_swscanf, text, wide_text(format), slots, "swscanf")
}

#[no_mangle]
unsafe extern "C" fn ios_fwscanf_impl(file: *mut AppleFile, format: *const i32, slots: *const u64) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        crate::apple_system::set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let result = scan!(host_fwscanf, host, wide_text(format), slots, "fwscanf");
    apple_files::sync_end_and_error(file, host);
    result
}

#[no_mangle]
unsafe extern "C" fn ios_wscanf_impl(format: *const i32, slots: *const u64) -> i32 {
    ios_fwscanf_impl(standard_input(), format, slots)
}

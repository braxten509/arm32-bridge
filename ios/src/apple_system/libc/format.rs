//! Variadic `printf`/`scanf` trampolines and formatted output helpers for Apple ARM64.
//!
//! Used by `super::register` and `crate::apple_system::extra` (which links directly against
//! `ios_printf_impl` and `ios_snprintf_impl`). Uses `super::{overflows, stop_overflow, variadic!}`,
//! `crate::apple_system::io::STDOUT_CELL`, and `crate::loader::{report, symbols, varargs}`.
//!
//! Main parts, in order: `variadic!` assembly trampolines, `sscanf`/`swscanf` pointer
//! forwarders (with the format fitted to the host), `stdout_file` and `printf`/`snprintf`/`puts`
//! implementations, and `register`.

use super::{overflows, stop_overflow};
use crate::apple_system::io::STDOUT_CELL;
use crate::loader::report;
use crate::loader::symbols::Registry;
use crate::loader::varargs::{self, Args};

const SCAN_SLOTS: usize = 16;

super::variadic!(ios_printf, 1, ios_printf_impl);
super::variadic!(ios_fprintf, 2, ios_fprintf_impl);
super::variadic!(ios_snprintf, 3, ios_snprintf_impl);
super::variadic!(ios_sprintf, 2, ios_sprintf_impl);
super::variadic!(ios_snprintf_chk, 5, ios_snprintf_chk_impl);
super::variadic!(ios_sprintf_chk, 4, ios_sprintf_chk_impl);
super::variadic!(ios_wprintf, 1, ios_wprintf_impl);
super::variadic!(ios_sscanf, 2, ios_sscanf_impl);
super::variadic!(ios_swscanf, 2, ios_swscanf_impl);

extern "C" {
    #[link_name = "sscanf"]
    fn host_sscanf(text: *const libc::c_char, format: *const libc::c_char, ...) -> i32;
    #[link_name = "swscanf"]
    fn host_swscanf(text: *const i32, format: *const i32, ...) -> i32;
}

trait CharsCount {
    fn chars_count(&self) -> i32;
}

impl CharsCount for Vec<u8> {
    fn chars_count(&self) -> i32 {
        String::from_utf8_lossy(self).chars().count() as i32
    }
}

pub fn stdout_file() -> *mut libc::FILE {
    unsafe { *(STDOUT_CELL.as_pointer()) as *mut libc::FILE }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("sscanf", ios_sscanf as usize);
    registry.function("swscanf", ios_swscanf as usize);
    registry.function("printf", ios_printf as usize);
    registry.function("puts", ios_puts as usize);
    registry.function("putchar", ios_putchar as usize);
    registry.function("fprintf", ios_fprintf as usize);
    registry.function("snprintf", ios_snprintf as usize);
    registry.function("sprintf", ios_sprintf as usize);
    registry.function("__snprintf_chk", ios_snprintf_chk as usize);
    registry.function("__sprintf_chk", ios_sprintf_chk as usize);
    registry.function("wprintf", ios_wprintf as usize);
    registry.function("vsnprintf", vsnprintf as usize);
    registry.function("vfprintf", vfprintf as usize);
}

// ----- sscanf / swscanf: every extra argument is a pointer -----

/// How many pointers a scanf format takes (`%%` and `%*...` take none).
fn scan_targets(format: impl Iterator<Item = u32>) -> usize {
    let mut count = 0;
    let mut chars = format.peekable();
    while let Some(unit) = chars.next() {
        if unit != '%' as u32 {
            continue;
        }
        match chars.peek() {
            Some(&next) if next == '%' as u32 => {
                chars.next();
            }
            Some(&next) if next == '*' as u32 => {}
            Some(_) => count += 1,
            None => {}
        }
    }
    count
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
                at = skip(skip(at, b"^"), b"]");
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

#[no_mangle]
unsafe extern "C" fn ios_sscanf_impl(text: *const libc::c_char, format: *const libc::c_char, slots: *const u64) -> i32 {
    let bytes = std::ffi::CStr::from_ptr(format).to_bytes();
    let pointers = scan_pointers(slots, scan_targets(bytes.iter().map(|&byte| byte as u32)), "sscanf");
    let format = host_scan_format(bytes);
    host_sscanf(
        text,
        format.as_ptr().cast(),
        pointers[0],
        pointers[1],
        pointers[2],
        pointers[3],
        pointers[4],
        pointers[5],
        pointers[6],
        pointers[7],
        pointers[8],
        pointers[9],
        pointers[10],
        pointers[11],
        pointers[12],
        pointers[13],
        pointers[14],
        pointers[15],
    )
}

#[no_mangle]
unsafe extern "C" fn ios_swscanf_impl(text: *const i32, format: *const i32, slots: *const u64) -> i32 {
    let mut length = 0;
    while *format.add(length) != 0 {
        length += 1;
    }
    let wide = std::slice::from_raw_parts(format as *const u32, length);
    let pointers = scan_pointers(slots, scan_targets(wide.iter().copied()), "swscanf");
    let format = host_scan_format(wide);
    host_swscanf(
        text,
        format.as_ptr().cast(),
        pointers[0],
        pointers[1],
        pointers[2],
        pointers[3],
        pointers[4],
        pointers[5],
        pointers[6],
        pointers[7],
        pointers[8],
        pointers[9],
        pointers[10],
        pointers[11],
        pointers[12],
        pointers[13],
        pointers[14],
        pointers[15],
    )
}

// ----- printf / puts / snprintf -----

fn host_write(file: *mut libc::FILE, text: &[u8]) {
    unsafe { libc::fwrite(text.as_ptr() as *const _, 1, text.len(), file) };
}

#[no_mangle]
unsafe extern "C" fn ios_printf_impl(format: *const libc::c_char, arguments: *const u64) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    host_write(stdout_file(), &text);
    text.len() as i32
}

/// puts: the text and a newline to standard output, like printf.
unsafe extern "C" fn ios_puts(text: *const libc::c_char) -> i32 {
    let mut bytes = varargs::null_terminated_bytes(text).to_vec();
    bytes.push(b'\n');
    host_write(stdout_file(), &bytes);
    bytes.len() as i32
}

/// Goes the same way as `printf`, so the two come out in the order they were written.
unsafe extern "C" fn ios_putchar(character: i32) -> i32 {
    let byte = character as u8;
    host_write(stdout_file(), &[byte]);
    i32::from(byte)
}

#[no_mangle]
unsafe extern "C" fn ios_fprintf_impl(
    file: *mut libc::FILE,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    host_write(file, &text);
    text.len() as i32
}

#[no_mangle]
unsafe extern "C" fn ios_snprintf_impl(
    buffer: *mut libc::c_char,
    size: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    varargs::write_bounded(buffer, size, &text)
}

#[no_mangle]
unsafe extern "C" fn ios_sprintf_impl(
    buffer: *mut libc::c_char,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    varargs::write_bounded(buffer, usize::MAX, &text)
}

#[no_mangle]
unsafe extern "C" fn ios_snprintf_chk_impl(
    buffer: *mut libc::c_char,
    size: usize,
    _flag: i32,
    room: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    if overflows(size, room) {
        stop_overflow("snprintf", size, room);
    }
    ios_snprintf_impl(buffer, size, format, arguments)
}

#[no_mangle]
unsafe extern "C" fn ios_sprintf_chk_impl(
    buffer: *mut libc::c_char,
    _flag: i32,
    room: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    if room <= i32::MAX as usize && overflows(text.len() + 1, room) {
        stop_overflow("sprintf", text.len() + 1, room);
    }
    varargs::write_bounded(buffer, usize::MAX, &text)
}

#[no_mangle]
unsafe extern "C" fn ios_wprintf_impl(format: *const i32, arguments: *const u64) -> i32 {
    let format = varargs::wide_to_utf8(format);
    let text = varargs::format(&format, &mut Args::new(arguments), false);
    host_write(stdout_file(), &text);
    text.chars_count()
}

unsafe extern "C" fn vsnprintf(
    buffer: *mut libc::c_char,
    size: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    ios_snprintf_impl(buffer, size, format, arguments)
}

unsafe extern "C" fn vfprintf(file: *mut libc::FILE, format: *const libc::c_char, arguments: *const u64) -> i32 {
    ios_fprintf_impl(file, format, arguments)
}

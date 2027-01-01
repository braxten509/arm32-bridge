//! Variadic `printf` trampolines and formatted output helpers for Apple ARM64.
//!
//! Used by `super::register` and `crate::apple_system::extra` (which links directly against
//! `ios_printf_impl` and `ios_snprintf_impl`). Uses `super::{overflows, stop_overflow, variadic!}`,
//! `crate::apple_system::io::STDOUT_CELL`, and `crate::loader::{symbols, varargs}`.
//!
//! Main parts, in order: `variadic!` assembly trampolines, `stdout_file` and `printf`/`snprintf`/`puts`
//! implementations, and `register`.

use super::apple_files::{self, AppleFile};
use super::{overflows, stop_overflow};
use crate::apple_system::io::STDOUT_CELL;
use crate::loader::symbols::Registry;
use crate::loader::varargs::{self, Args};

super::variadic!(ios_printf, 1, ios_printf_impl);
super::variadic!(ios_fprintf, 2, ios_fprintf_impl);
super::variadic!(ios_snprintf, 3, ios_snprintf_impl);
super::variadic!(ios_sprintf, 2, ios_sprintf_impl);
super::variadic!(ios_snprintf_chk, 5, ios_snprintf_chk_impl);
super::variadic!(ios_sprintf_chk, 4, ios_sprintf_chk_impl);
super::variadic!(ios_wprintf, 1, ios_wprintf_impl);
super::variadic!(ios_dprintf, 2, ios_dprintf_impl);
super::variadic!(ios_gzprintf, 2, ios_gzprintf_impl);
super::variadic!(ios_printf_in_locale, 2, ios_printf_in_locale_impl);
super::variadic!(ios_fprintf_in_locale, 3, ios_fprintf_in_locale_impl);
super::variadic!(ios_sprintf_in_locale, 3, ios_sprintf_in_locale_impl);
super::variadic!(ios_asprintf_in_locale, 3, ios_asprintf_in_locale_impl);
super::variadic!(ios_swprintf, 3, ios_swprintf_impl);
super::variadic!(ios_fwprintf, 2, ios_fwprintf_impl);

trait CharsCount {
    fn chars_count(&self) -> i32;
}

impl CharsCount for Vec<u8> {
    fn chars_count(&self) -> i32 {
        String::from_utf8_lossy(self).chars().count() as i32
    }
}

pub fn stdout_file() -> *mut AppleFile {
    unsafe { *(STDOUT_CELL.as_pointer()) as *mut AppleFile }
}

pub(super) fn register(registry: &mut Registry) {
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
    registry.function("vsprintf", ios_sprintf_impl as usize);
    registry.function("__vsprintf_chk", ios_sprintf_chk_impl as usize);
    registry.function("dprintf", ios_dprintf as usize);
    registry.function("vdprintf", ios_dprintf_impl as usize);
    registry.function("gzprintf", ios_gzprintf as usize);
    registry.function("gzvprintf", ios_gzprintf_impl as usize);
    registry.function("printf_l", ios_printf_in_locale as usize);
    registry.function("vprintf_l", ios_printf_in_locale_impl as usize);
    registry.function("fprintf_l", ios_fprintf_in_locale as usize);
    registry.function("vfprintf_l", ios_fprintf_in_locale_impl as usize);
    registry.function("sprintf_l", ios_sprintf_in_locale as usize);
    registry.function("vsprintf_l", ios_sprintf_in_locale_impl as usize);
    registry.function("asprintf_l", ios_asprintf_in_locale as usize);
    registry.function("vasprintf_l", ios_asprintf_in_locale_impl as usize);
    registry.function("vsnprintf_l", bounded_in_locale as usize);
    registry.function("swprintf", ios_swprintf as usize);
    registry.function("vswprintf", ios_swprintf_impl as usize);
    registry.function("fwprintf", ios_fwprintf as usize);
    registry.function("vfwprintf", ios_fwprintf_impl as usize);
    registry.function("vwprintf", ios_wprintf_impl as usize);
}

// ----- printf / puts / snprintf -----

fn host_write(file: *mut AppleFile, text: &[u8]) {
    unsafe { apple_files::ios_fwrite(text.as_ptr().cast(), 1, text.len(), file) };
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
unsafe extern "C" fn ios_fprintf_impl(file: *mut AppleFile, format: *const libc::c_char, arguments: *const u64) -> i32 {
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
    let text = varargs::format_wide(&format, &mut Args::new(arguments));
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

unsafe extern "C" fn vfprintf(file: *mut AppleFile, format: *const libc::c_char, arguments: *const u64) -> i32 {
    ios_fprintf_impl(file, format, arguments)
}

/// `dprintf` and `vdprintf`: to an open file's number.
#[no_mangle]
unsafe extern "C" fn ios_dprintf_impl(descriptor: i32, format: *const libc::c_char, arguments: *const u64) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    let mut rest = text.as_slice();
    while !rest.is_empty() {
        match libc::write(descriptor, rest.as_ptr().cast(), rest.len()) {
            count if count > 0 => rest = &rest[count as usize..],
            _ if *crate::apple_system::host_errno() == libc::EINTR => {}
            _ => return -1,
        }
    }
    text.len() as i32
}

/// `gzprintf` and `gzvprintf`: packed into a file zlib has open. Answers how much was written, 0 for a failure.
#[no_mangle]
unsafe extern "C" fn ios_gzprintf_impl(file: usize, format: *const libc::c_char, arguments: *const u64) -> i32 {
    let text = varargs::format(varargs::null_terminated_bytes(format), &mut Args::new(arguments), false);
    let Some(address) = crate::loader::system_symbols::zlib_function("gzwrite") else {
        return 0;
    };
    let write: extern "C" fn(usize, *const u8, u32) -> i32 = std::mem::transmute(address);
    write(file, text.as_ptr(), text.len() as u32)
}

// ----- `_l` forms: numbers look the same in every locale a game can have here -----

#[no_mangle]
unsafe extern "C" fn ios_printf_in_locale_impl(
    _locale: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    ios_printf_impl(format, arguments)
}

#[no_mangle]
unsafe extern "C" fn ios_fprintf_in_locale_impl(
    file: *mut AppleFile,
    _locale: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    ios_fprintf_impl(file, format, arguments)
}

#[no_mangle]
unsafe extern "C" fn ios_sprintf_in_locale_impl(
    buffer: *mut libc::c_char,
    _locale: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    ios_sprintf_impl(buffer, format, arguments)
}

#[no_mangle]
unsafe extern "C" fn ios_asprintf_in_locale_impl(
    out: *mut *mut libc::c_char,
    _locale: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    crate::apple_system::extra::ios_vasprintf(out, format, arguments)
}

unsafe extern "C" fn bounded_in_locale(
    buffer: *mut libc::c_char,
    size: usize,
    _locale: usize,
    format: *const libc::c_char,
    arguments: *const u64,
) -> i32 {
    ios_snprintf_impl(buffer, size, format, arguments)
}

// ----- Wide text -----

/// `swprintf`: a text that does not fit is an error, unlike with `snprintf`.
#[no_mangle]
unsafe extern "C" fn ios_swprintf_impl(
    buffer: *mut i32,
    size: usize,
    format: *const i32,
    arguments: *const u64,
) -> i32 {
    let format = varargs::wide_to_utf8(format);
    let text = varargs::format_wide(&format, &mut Args::new(arguments));
    let characters: Vec<i32> = String::from_utf8_lossy(&text)
        .chars()
        .map(|character| character as i32)
        .collect();
    if size == 0 || buffer.is_null() {
        return -1;
    }
    let copied = characters.len().min(size - 1);
    std::ptr::copy_nonoverlapping(characters.as_ptr(), buffer, copied);
    *buffer.add(copied) = 0;
    if copied < characters.len() {
        crate::apple_system::set_host_errno(libc::EOVERFLOW);
        return -1;
    }
    copied as i32
}

#[no_mangle]
unsafe extern "C" fn ios_fwprintf_impl(file: *mut AppleFile, format: *const i32, arguments: *const u64) -> i32 {
    let format = varargs::wide_to_utf8(format);
    let text = varargs::format_wide(&format, &mut Args::new(arguments));
    host_write(file, &text);
    text.chars_count()
}

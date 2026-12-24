//! The C functions libc++ calls that no stand-in is registered for, answering as Apple's C locale.
//!
//! Used by `super::cxx_newer` when the registry lacks a name; a registered stand-in always wins,
//! and none of these is registered for games. Uses `crate::apple_system` (errno, character classes
//! and the printf/scanf stand-ins) and `super::{symbols, varargs}`.
//!
//! Main parts, in order: constants, `fallback` (the name table), locales and message catalogs,
//! C-locale conversions and character classes, wide stdio, errors, time and formatting.

use std::ffi::{c_char, c_void, CStr};

use super::symbols::Registry;
use super::varargs;
use crate::apple_system::io::{apple_errno, linux_errno};
use crate::apple_system::libc::maskrune;

/// Apple's `_CTYPE_*` class bits.
const ALPHA: u64 = 0x100;
const CONTROL: u64 = 0x200;
const DIGIT: u64 = 0x400;
const LOWER: u64 = 0x1000;
const PUNCTUATION: u64 = 0x2000;
const SPACE: u64 = 0x4000;
const UPPER: u64 = 0x8000;
const HEX_DIGIT: u64 = 0x10000;
const BLANK: u64 = 0x20000;
const PRINTABLE: u64 = 0x40000;

/// Apple's clock ids (`<time.h>`).
const APPLE_CLOCK_REALTIME: i32 = 0;
const APPLE_CLOCK_MONOTONIC_RAW: i32 = 4;
const APPLE_CLOCK_MONOTONIC_RAW_APPROXIMATE: i32 = 5;
const APPLE_CLOCK_MONOTONIC: i32 = 6;
const APPLE_CLOCK_UPTIME_RAW: i32 = 8;
const APPLE_CLOCK_UPTIME_RAW_APPROXIMATE: i32 = 9;
const APPLE_CLOCK_PROCESS_TIME: i32 = 12;
const APPLE_CLOCK_THREAD_TIME: i32 = 16;

/// The C locale's highest character: one byte is one character.
const LAST_BYTE_CHARACTER: i32 = 0xFF;
const WIDE_END: i32 = -1;
/// mbrtowc's "more bytes are needed" and "not a character".
const INCOMPLETE: usize = -2isize as usize;
const INVALID: usize = usize::MAX;
/// `<langinfo.h>`'s "no such catalog" handle.
const NO_CATALOG: isize = -1;
/// `struct lconv`'s "not available" value for its small numbers: Apple's `CHAR_MAX` (its `char` is
/// signed; the host's is not).
const UNAVAILABLE: c_char = 127;
const LCONV_TEXTS: usize = 10;
const LCONV_NUMBERS: usize = 14;

#[repr(C)]
struct NumberFormat {
    texts: [*const c_char; LCONV_TEXTS],
    numbers: [c_char; LCONV_NUMBERS],
}

// The text never changes, so sharing its pointers is sound.
unsafe impl Sync for NumberFormat {}

static PLAIN_NUMBER_FORMAT: NumberFormat = NumberFormat {
    texts: [
        c".".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
        c"".as_ptr(),
    ],
    numbers: [UNAVAILABLE; LCONV_NUMBERS],
};

// Apple passes the variadic arguments on the stack: hand their address on as the last argument,
// dropping the locale, to the stand-in of the same function without one.
std::arch::global_asm!(
    ".p2align 2",
    "gamebridge_snprintf_l:",
    "mov x2, x3",
    "mov x3, sp",
    "b ios_snprintf_impl",
    ".p2align 2",
    "gamebridge_asprintf_l:",
    "mov x1, x2",
    "mov x2, sp",
    "b ios_asprintf_impl",
    ".p2align 2",
    "gamebridge_sscanf_l:",
    "mov x1, x2",
    "mov x2, sp",
    "b ios_sscanf_impl",
    ".p2align 2",
    "gamebridge_swprintf:",
    "mov x3, sp",
    "b {swprintf}",
    ".globl gamebridge_snprintf_l",
    ".globl gamebridge_asprintf_l",
    ".globl gamebridge_sscanf_l",
    ".globl gamebridge_swprintf",
    swprintf = sym wide_format,
);

extern "C" {
    fn gamebridge_snprintf_l();
    fn gamebridge_asprintf_l();
    fn gamebridge_sscanf_l();
    fn gamebridge_swprintf();
    fn strtof(text: *const c_char, end: *mut *mut c_char) -> f32;
    fn strxfrm(destination: *mut c_char, source: *const c_char, length: usize) -> usize;
    fn wcsxfrm(destination: *mut i32, source: *const i32, length: usize) -> usize;
    fn wmemchr(text: *const i32, character: i32, length: usize) -> *mut i32;
}

/// The stand-in for `name`, or None when this file doesn't have one either.
pub fn fallback(registry: &Registry, name: &str) -> Option<usize> {
    // The C locale makes the locale argument, which comes last, mean nothing.
    let same_as = match name {
        "strtod_l" | "strtold" | "strtold_l" => Some("strtod"),
        "strtoll_l" => Some("strtoll"),
        "strtoull_l" => Some("strtoull"),
        "strcoll_l" => Some("strcmp"),
        "strftime_l" => Some("strftime"),
        "wcscoll_l" => Some("wcscmp"),
        "wcstold" => Some("wcstod"),
        "toupper" | "toupper_l" | "towupper_l" => Some("__toupper"),
        "tolower" | "tolower_l" | "towlower_l" => Some("__tolower"),
        _ => None,
    };
    if let Some(other) = same_as {
        return registry.get(other).map(|entry| entry.0);
    }
    let address = match name {
        "newlocale" => new_locale as *const () as usize,
        "freelocale" => free_locale as *const () as usize,
        "localeconv_l" => number_format as *const () as usize,
        "___mb_cur_max_l" => bytes_per_character as *const () as usize,
        "catopen" => catalog_open as *const () as usize,
        "catgets" => catalog_message as *const () as usize,
        "catclose" => catalog_close as *const () as usize,
        "mbrtowc_l" => bytes_to_wide as *const () as usize,
        "mbrlen_l" => character_length as *const () as usize,
        "mbtowc_l" => bytes_to_wide_stateless as *const () as usize,
        "mbsrtowcs_l" => string_to_wide as *const () as usize,
        "mbsnrtowcs_l" => counted_string_to_wide as *const () as usize,
        "wcrtomb_l" => wide_to_bytes as *const () as usize,
        "wcsnrtombs_l" => counted_wide_to_string as *const () as usize,
        "btowc_l" => byte_to_wide as *const () as usize,
        "wctob_l" => wide_to_byte as *const () as usize,
        "iswalpha_l" => is_alphabetic as *const () as usize,
        "iswblank_l" => is_blank as *const () as usize,
        "iswcntrl_l" => is_control as *const () as usize,
        "iswdigit_l" | "isdigit_l" => is_digit as *const () as usize,
        "iswlower_l" => is_lower as *const () as usize,
        "iswprint_l" => is_printable as *const () as usize,
        "iswpunct_l" => is_punctuation as *const () as usize,
        "iswspace_l" => is_space as *const () as usize,
        "iswupper_l" => is_upper as *const () as usize,
        "iswxdigit_l" | "isxdigit_l" => is_hex_digit as *const () as usize,
        "iswctype_l" => is_of_class as *const () as usize,
        "getwc" => get_wide as *const () as usize,
        "fputwc" => put_wide as *const () as usize,
        "ungetwc" => unget_wide as *const () as usize,
        "ungetc" => libc::ungetc as *const () as usize,
        "strtof" | "strtof_l" => strtof as *const () as usize,
        "strxfrm_l" => strxfrm as *const () as usize,
        "wcsxfrm_l" => wcsxfrm as *const () as usize,
        "wmemchr" => wmemchr as *const () as usize,
        "strerror_r" => error_text as *const () as usize,
        "clock_gettime" => clock_time as *const () as usize,
        "snprintf_l" => gamebridge_snprintf_l as *const () as usize,
        "asprintf_l" => gamebridge_asprintf_l as *const () as usize,
        "sscanf_l" => gamebridge_sscanf_l as *const () as usize,
        "swprintf" => gamebridge_swprintf as *const () as usize,
        _ => return None,
    };
    Some(address)
}

fn set_errno(linux: i32) {
    unsafe { *crate::apple_system::host_errno() = linux };
}

// ----- locales and message catalogs -----

/// Only the C locale exists here; other names fail as an unknown locale does on Apple.
extern "C" fn new_locale(_mask: i32, name: *const c_char, _base: usize) -> usize {
    static PLAIN_LOCALE: u8 = 0;
    let known = !name.is_null() && matches!(unsafe { CStr::from_ptr(name) }.to_bytes(), b"" | b"C" | b"POSIX");
    if !known {
        set_errno(libc::ENOENT);
        return 0;
    }
    std::ptr::addr_of!(PLAIN_LOCALE) as usize
}

extern "C" fn free_locale(_locale: usize) -> i32 {
    0
}

extern "C" fn number_format(_locale: usize) -> *const NumberFormat {
    &PLAIN_NUMBER_FORMAT
}

extern "C" fn bytes_per_character(_locale: usize) -> i32 {
    1
}

/// No message catalogs exist, as for an app that ships none.
extern "C" fn catalog_open(_name: *const c_char, _flags: i32) -> isize {
    set_errno(libc::ENOENT);
    NO_CATALOG
}

extern "C" fn catalog_message(_catalog: isize, _set: i32, _message: i32, fallback: *const c_char) -> *const c_char {
    set_errno(libc::EBADF);
    fallback
}

extern "C" fn catalog_close(_catalog: isize) -> i32 {
    set_errno(libc::EBADF);
    -1
}

// ----- C-locale conversions -----

extern "C" fn bytes_to_wide(wide: *mut i32, bytes: *const u8, count: usize, _state: *mut c_void) -> usize {
    if bytes.is_null() {
        return 0;
    }
    if count == 0 {
        return INCOMPLETE;
    }
    let byte = unsafe { *bytes };
    if !wide.is_null() {
        unsafe { *wide = i32::from(byte) };
    }
    usize::from(byte != 0)
}

extern "C" fn character_length(bytes: *const u8, count: usize, state: *mut c_void) -> usize {
    bytes_to_wide(std::ptr::null_mut(), bytes, count, state)
}

extern "C" fn bytes_to_wide_stateless(wide: *mut i32, bytes: *const u8, count: usize) -> i32 {
    match bytes_to_wide(wide, bytes, count, std::ptr::null_mut()) {
        INCOMPLETE => {
            set_errno(libc::EILSEQ);
            -1
        }
        length => length as i32,
    }
}

extern "C" fn counted_string_to_wide(
    wide: *mut i32,
    source: *mut *const u8,
    bytes: usize,
    room: usize,
    _state: *mut c_void,
) -> usize {
    let start = unsafe { *source };
    let mut count = 0;
    while count < bytes && (wide.is_null() || count < room) {
        let byte = unsafe { *start.add(count) };
        if !wide.is_null() {
            unsafe { *wide.add(count) = i32::from(byte) };
        }
        if byte == 0 {
            if !wide.is_null() {
                unsafe { *source = std::ptr::null() };
            }
            return count;
        }
        count += 1;
    }
    if !wide.is_null() {
        unsafe { *source = start.add(count) };
    }
    count
}

extern "C" fn string_to_wide(wide: *mut i32, source: *mut *const u8, room: usize, state: *mut c_void) -> usize {
    counted_string_to_wide(wide, source, usize::MAX, room, state)
}

extern "C" fn wide_to_bytes(bytes: *mut u8, wide: i32, _state: *mut c_void) -> usize {
    if bytes.is_null() {
        return 1;
    }
    if !(0..=LAST_BYTE_CHARACTER).contains(&wide) {
        set_errno(libc::EILSEQ);
        return INVALID;
    }
    unsafe { *bytes = wide as u8 };
    1
}

extern "C" fn counted_wide_to_string(
    bytes: *mut u8,
    source: *mut *const i32,
    characters: usize,
    room: usize,
    _state: *mut c_void,
) -> usize {
    let start = unsafe { *source };
    let mut count = 0;
    while count < characters && (bytes.is_null() || count < room) {
        let wide = unsafe { *start.add(count) };
        if !(0..=LAST_BYTE_CHARACTER).contains(&wide) {
            if !bytes.is_null() {
                unsafe { *source = start.add(count) };
            }
            set_errno(libc::EILSEQ);
            return INVALID;
        }
        if !bytes.is_null() {
            unsafe { *bytes.add(count) = wide as u8 };
        }
        if wide == 0 {
            if !bytes.is_null() {
                unsafe { *source = std::ptr::null() };
            }
            return count;
        }
        count += 1;
    }
    if !bytes.is_null() {
        unsafe { *source = start.add(count) };
    }
    count
}

extern "C" fn byte_to_wide(character: i32) -> i32 {
    if character == libc::EOF {
        WIDE_END
    } else {
        i32::from(character as u8)
    }
}

extern "C" fn wide_to_byte(wide: i32) -> i32 {
    if (0..=LAST_BYTE_CHARACTER).contains(&wide) {
        wide
    } else {
        libc::EOF
    }
}

// ----- character classes -----

macro_rules! class_test {
    ($($name:ident => $class:ident),* $(,)?) => {
        $(
            extern "C" fn $name(character: i32) -> i32 {
                i32::from(maskrune(character, $class) != 0)
            }
        )*
    };
}

class_test!(
    is_alphabetic => ALPHA,
    is_blank => BLANK,
    is_control => CONTROL,
    is_digit => DIGIT,
    is_lower => LOWER,
    is_printable => PRINTABLE,
    is_punctuation => PUNCTUATION,
    is_space => SPACE,
    is_upper => UPPER,
    is_hex_digit => HEX_DIGIT,
);

extern "C" fn is_of_class(character: i32, class: u64) -> i32 {
    i32::from(maskrune(character, class) != 0)
}

// ----- wide stdio: bytes, as the C locale writes wide characters -----

extern "C" fn get_wide(file: *mut libc::FILE) -> i32 {
    let byte = unsafe { libc::fgetc(file) };
    byte_to_wide(byte)
}

extern "C" fn put_wide(wide: i32, file: *mut libc::FILE) -> i32 {
    if !(0..=LAST_BYTE_CHARACTER).contains(&wide) {
        set_errno(libc::EILSEQ);
        return WIDE_END;
    }
    if unsafe { libc::fputc(wide, file) } == libc::EOF {
        WIDE_END
    } else {
        wide
    }
}

extern "C" fn unget_wide(wide: i32, file: *mut libc::FILE) -> i32 {
    if !(0..=LAST_BYTE_CHARACTER).contains(&wide) || unsafe { libc::ungetc(wide, file) } == libc::EOF {
        return WIDE_END;
    }
    wide
}

// ----- errors, time and formatting -----

/// Apple's strerror_r: 0, or EINVAL for an unknown number, or ERANGE when the text was cut.
extern "C" fn error_text(number: i32, buffer: *mut c_char, size: usize) -> i32 {
    let known = linux_errno(number).filter(|_| number != 0);
    let text = match known {
        Some(linux) => unsafe { CStr::from_ptr(libc::strerror(linux)).to_bytes().to_vec() },
        None if number == 0 => b"Undefined error: 0".to_vec(),
        None => format!("Unknown error: {number}").into_bytes(),
    };
    unsafe { varargs::write_bounded(buffer, size, &text) };
    if text.len() >= size {
        apple_errno(libc::ERANGE)
    } else if known.is_none() && number != 0 {
        apple_errno(libc::EINVAL)
    } else {
        0
    }
}

extern "C" fn clock_time(clock: i32, time: *mut libc::timespec) -> i32 {
    let host = match clock {
        APPLE_CLOCK_REALTIME => libc::CLOCK_REALTIME,
        APPLE_CLOCK_MONOTONIC_RAW | APPLE_CLOCK_MONOTONIC_RAW_APPROXIMATE => libc::CLOCK_MONOTONIC_RAW,
        APPLE_CLOCK_MONOTONIC => libc::CLOCK_BOOTTIME,
        APPLE_CLOCK_UPTIME_RAW | APPLE_CLOCK_UPTIME_RAW_APPROXIMATE => libc::CLOCK_MONOTONIC,
        APPLE_CLOCK_PROCESS_TIME => libc::CLOCK_PROCESS_CPUTIME_ID,
        APPLE_CLOCK_THREAD_TIME => libc::CLOCK_THREAD_CPUTIME_ID,
        _ => {
            set_errno(libc::EINVAL);
            return -1;
        }
    };
    unsafe { libc::clock_gettime(host, time) }
}

/// swprintf: -1 when the text and its end mark don't fit in `room` wide characters.
unsafe extern "C" fn wide_format(buffer: *mut i32, room: usize, format: *const i32, arguments: *const u64) -> i32 {
    let format = varargs::wide_to_utf8(format);
    let text = varargs::format(&format, &mut varargs::Args::new(arguments), false);
    let characters: Vec<i32> = String::from_utf8_lossy(&text)
        .chars()
        .map(|character| character as i32)
        .collect();
    if room == 0 {
        set_errno(libc::EOVERFLOW);
        return -1;
    }
    let kept = characters.len().min(room - 1);
    std::ptr::copy_nonoverlapping(characters.as_ptr(), buffer, kept);
    *buffer.add(kept) = 0;
    if kept < characters.len() {
        set_errno(libc::EOVERFLOW);
        return -1;
    }
    kept as i32
}

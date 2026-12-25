//! The rest of Apple's C string functions.
//!
//! Tokens, copies that say where they ended, bit searches, byte swaps and signal texts.
//!
//! Used by `super::register`. Uses `super::text_functions` (tokens), `super::{overflows,
//! stop_overflow}`, the host's `libc` and `crate::loader::symbols`.
//!
//! The locales here are "C" and UTF-8, which put text in the same order, so `strcoll` is `strcmp`
//! and `_l` calls ignore their `locale_t`.
//!
//! Main parts, in order: signal texts, `register`, tokens, copies, searches, bits and bytes, file
//! kinds as text, and the checked copies.

use std::sync::atomic::{AtomicPtr, Ordering};

use libc::c_char;

use super::text_functions::split_tokens;
use super::{overflows, stop_overflow};
use crate::loader::symbols::{lasting_text, leak, leak_cstr, Registry};

/// Apple's `sys_siglist`, from number 0 to 31, and the short names in `sys_signame`.
const SIGNAL_TEXTS: [(&str, &str); 32] = [
    ("", "Signal 0"),
    ("hup", "Hangup"),
    ("int", "Interrupt"),
    ("quit", "Quit"),
    ("ill", "Illegal instruction"),
    ("trap", "Trace/BPT trap"),
    ("abrt", "Abort trap"),
    ("emt", "EMT trap"),
    ("fpe", "Floating point exception"),
    ("kill", "Killed"),
    ("bus", "Bus error"),
    ("segv", "Segmentation fault"),
    ("sys", "Bad system call"),
    ("pipe", "Broken pipe"),
    ("alrm", "Alarm clock"),
    ("term", "Terminated"),
    ("urg", "Urgent I/O condition"),
    ("stop", "Suspended (signal)"),
    ("tstp", "Suspended"),
    ("cont", "Continued"),
    ("chld", "Child exited"),
    ("ttin", "Stopped (tty input)"),
    ("ttou", "Stopped (tty output)"),
    ("io", "I/O possible"),
    ("xcpu", "Cputime limit exceeded"),
    ("xfsz", "Filesize limit exceeded"),
    ("vtalrm", "Virtual timer expired"),
    ("prof", "Profiling timer expired"),
    ("winch", "Window size changes"),
    ("info", "Information request"),
    ("usr1", "User defined signal 1"),
    ("usr2", "User defined signal 2"),
];
const KIND_BITS: u32 = 0o170_000;
/// File kinds and their letter in `ls -l`.
const KIND_LETTERS: [(u32, u8); 7] = [
    (0o040_000, b'd'),
    (0o020_000, b'c'),
    (0o060_000, b'b'),
    (0o100_000, b'-'),
    (0o120_000, b'l'),
    (0o140_000, b's'),
    (0o010_000, b'p'),
];

extern "C" {
    fn stpcpy(to: *mut c_char, from: *const c_char) -> *mut c_char;
    fn stpncpy(to: *mut c_char, from: *const c_char, count: usize) -> *mut c_char;
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "strtok": next_token, "strsep": take_field, "strcoll": libc::strcmp, "strcoll_l": libc::strcmp,
        "strcasecmp_l": libc::strcasecmp, "strncasecmp_l": libc::strncasecmp,
        "strxfrm": copy_for_order, "strxfrm_l": copy_for_order, "stpcpy": stpcpy, "stpncpy": stpncpy,
        "strnstr": find_within, "strmode": describe_mode, "strsignal": signal_text, "psignal": print_signal, "index": libc::strchr,
        "rindex": libc::strrchr, "bcmp": libc::memcmp, "timingsafe_bcmp": differ, "swab": swap_pairs,
        "memset_pattern8": fill_with_eight, "ffs": first_bit, "ffsl": first_bit_long, "ffsll": first_bit_long,
        "fls": last_bit, "flsl": last_bit_long, "flsll": last_bit_long, "__bzero": super::libc_bzero,
        "__strncat_chk": append_checked, "__stpcpy_chk": copy_checked, "__stpncpy_chk": copy_bounded_checked,
        "__strlcpy_chk": copy_fitting_checked, "__strlcat_chk": append_fitting_checked,
    );
    registry.data("sys_siglist", leak(SIGNAL_TEXTS.map(|(_, text)| leak_cstr(text))));
    registry.data("sys_signame", leak(SIGNAL_TEXTS.map(|(name, _)| leak_cstr(name))));
}

// ----- Tokens -----

unsafe extern "C" fn next_token(text: *mut u8, separators: *const c_char) -> *mut u8 {
    static REST: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
    let mut rest = REST.load(Ordering::Relaxed);
    let token = split_tokens(text, separators, &mut rest);
    REST.store(rest, Ordering::Relaxed);
    token
}

/// `strsep`: the field up to the next separator; an empty field counts.
unsafe extern "C" fn take_field(text: *mut *mut u8, separators: *const u8) -> *mut u8 {
    let field = *text;
    if field.is_null() {
        return field;
    }
    let length = libc::strcspn(field.cast(), separators.cast());
    let end = field.add(length);
    if *end == 0 {
        *text = std::ptr::null_mut();
    } else {
        *end = 0;
        *text = end.add(1);
    }
    field
}

// ----- Copies -----

/// `strxfrm`: text order is byte order, so the text itself is its sort key.
unsafe extern "C" fn copy_for_order(to: *mut c_char, from: *const c_char, room: usize) -> usize {
    copy_fitting(to, from, room)
}

/// What `strlcpy` does: as much as fits, always ended, answering the whole length.
unsafe fn copy_fitting(to: *mut c_char, from: *const c_char, room: usize) -> usize {
    let length = libc::strlen(from);
    if room > 0 {
        let copied = length.min(room - 1);
        std::ptr::copy_nonoverlapping(from, to, copied);
        *to.add(copied) = 0;
    }
    length
}

/// What `strlcat` does.
unsafe fn append_fitting(to: *mut c_char, from: *const c_char, room: usize) -> usize {
    let there = libc::strnlen(to, room);
    if there == room {
        return room + libc::strlen(from);
    }
    there + copy_fitting(to.add(there), from, room - there)
}

unsafe extern "C" fn fill_with_eight(to: *mut u8, pattern: *const u8, length: usize) {
    super::fill_with_pattern(to, pattern, 8, length);
}

/// `swab`: copies pairs of bytes the other way around; an odd last byte is left out.
unsafe extern "C" fn swap_pairs(from: *const u8, to: *mut u8, length: isize) {
    for pair in 0..length.max(0) as usize / 2 {
        let (first, second) = (*from.add(pair * 2), *from.add(pair * 2 + 1));
        *to.add(pair * 2) = second;
        *to.add(pair * 2 + 1) = first;
    }
}

// ----- Searches -----

/// `strnstr`: where `wanted` starts in the first `length` characters of `text`, or null.
unsafe extern "C" fn find_within(text: *const c_char, wanted: *const c_char, length: usize) -> *const c_char {
    let wanted = std::ffi::CStr::from_ptr(wanted).to_bytes();
    if wanted.is_empty() {
        return text;
    }
    let bytes = std::slice::from_raw_parts(text.cast::<u8>(), libc::strnlen(text, length));
    match bytes.windows(wanted.len()).position(|part| part == wanted) {
        Some(at) => text.add(at),
        None => std::ptr::null(),
    }
}

/// `timingsafe_bcmp`: 1 when the bytes differ, always after looking at all of them.
unsafe extern "C" fn differ(first: *const u8, second: *const u8, length: usize) -> i32 {
    let difference = (0..length).fold(0, |seen, at| {
        seen | first.add(at).read_volatile() ^ second.add(at).read_volatile()
    });
    i32::from(difference != 0)
}

// ----- Bits, counted from 1; 0 when there is none -----

extern "C" fn first_bit(value: i32) -> i32 {
    first_bit_long(i64::from(value as u32))
}

extern "C" fn first_bit_long(value: i64) -> i32 {
    if value == 0 {
        0
    } else {
        value.trailing_zeros() as i32 + 1
    }
}

extern "C" fn last_bit(value: i32) -> i32 {
    32 - value.leading_zeros() as i32
}

extern "C" fn last_bit_long(value: i64) -> i32 {
    64 - value.leading_zeros() as i32
}

// ----- Texts -----

extern "C" fn signal_text(signal: i32) -> usize {
    match SIGNAL_TEXTS.get(signal as usize) {
        Some((_, text)) if signal > 0 => lasting_text(&format!("{text}: {signal}")),
        _ => lasting_text(&format!("Unknown signal: {signal}")),
    }
}

/// `psignal`: "text: signal" on standard error.
unsafe extern "C" fn print_signal(signal: i32, text: *const c_char) {
    let meaning = std::ffi::CStr::from_ptr(signal_text(signal) as *const c_char).to_string_lossy();
    match text.is_null() || *text == 0 {
        true => eprintln!("{meaning}"),
        false => eprintln!("{}: {meaning}", std::ffi::CStr::from_ptr(text).to_string_lossy()),
    }
}

/// `strmode`: a file's kind and rights as `ls -l` shows them, with a space at the end.
unsafe extern "C" fn describe_mode(mode: i32, out: *mut u8) {
    let mode = mode as u32;
    let kind = KIND_LETTERS
        .iter()
        .find(|(kind, _)| mode & KIND_BITS == *kind)
        .map_or(b'?', |(_, letter)| *letter);
    let mut text = [kind; 12];
    for (at, letter) in b"rwxrwxrwx".iter().enumerate() {
        text[at + 1] = if mode & (0o400 >> at) != 0 { *letter } else { b'-' };
    }
    for (at, bit, runs, stays) in [
        (3, 0o4000, b's', b'S'),
        (6, 0o2000, b's', b'S'),
        (9, 0o1000, b't', b'T'),
    ] {
        if mode & bit != 0 {
            text[at] = if text[at] == b'x' { runs } else { stays };
        }
    }
    text[10] = b' ';
    text[11] = 0;
    std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len());
}

// ----- Copies with the room the compiler knew about -----

unsafe extern "C" fn append_checked(to: *mut c_char, from: *const c_char, count: usize, room: usize) -> *mut c_char {
    let needed = libc::strlen(to) + libc::strnlen(from, count) + 1;
    if overflows(needed, room) {
        stop_overflow("strncat", needed, room);
    }
    libc::strncat(to, from, count)
}

unsafe extern "C" fn copy_checked(to: *mut c_char, from: *const c_char, room: usize) -> *mut c_char {
    let needed = libc::strlen(from) + 1;
    if overflows(needed, room) {
        stop_overflow("stpcpy", needed, room);
    }
    stpcpy(to, from)
}

unsafe extern "C" fn copy_bounded_checked(
    to: *mut c_char,
    from: *const c_char,
    count: usize,
    room: usize,
) -> *mut c_char {
    if overflows(count, room) {
        stop_overflow("stpncpy", count, room);
    }
    stpncpy(to, from, count)
}

unsafe extern "C" fn copy_fitting_checked(to: *mut c_char, from: *const c_char, size: usize, room: usize) -> usize {
    if overflows(size, room) {
        stop_overflow("strlcpy", size, room);
    }
    copy_fitting(to, from, size)
}

unsafe extern "C" fn append_fitting_checked(to: *mut c_char, from: *const c_char, size: usize, room: usize) -> usize {
    if overflows(size, room) {
        stop_overflow("strlcat", size, room);
    }
    append_fitting(to, from, size)
}

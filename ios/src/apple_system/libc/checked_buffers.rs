//! The bounds-checked copies and fills Apple's compiler swaps in (`__*_chk`).
//!
//! Used by `super::register`. Uses `super::{overflows, stop_overflow}` and
//! `crate::loader::symbols`.
//!
//! Each gets the room the compiler knew of as its last argument (all ones when it knew
//! none) and stops the game on an overflow, as Apple aborts it.
//!
//! Main parts, in order: `register`, then `__memmove_chk`, `__memset_chk`, `__strcpy_chk`
//! and `__strncpy_chk`.

use super::{overflows, stop_overflow};
use crate::loader::symbols::Registry;
use libc::c_char;

pub(super) fn register(registry: &mut Registry) {
    registry.function("__memmove_chk", move_checked as usize);
    registry.function("__memset_chk", fill_checked as usize);
    registry.function("__strcpy_chk", copy_text_checked as usize);
    registry.function("__strncpy_chk", copy_bounded_text_checked as usize);
}

unsafe extern "C" fn move_checked(destination: *mut u8, source: *const u8, length: usize, room: usize) -> *mut u8 {
    if overflows(length, room) {
        stop_overflow("memmove", length, room);
    }
    std::ptr::copy(source, destination, length);
    destination
}

unsafe extern "C" fn fill_checked(destination: *mut u8, byte: i32, length: usize, room: usize) -> *mut u8 {
    if overflows(length, room) {
        stop_overflow("memset", length, room);
    }
    std::ptr::write_bytes(destination, byte as u8, length);
    destination
}

unsafe extern "C" fn copy_text_checked(destination: *mut c_char, source: *const c_char, room: usize) -> *mut c_char {
    let needed = libc::strlen(source) + 1;
    if overflows(needed, room) {
        stop_overflow("strcpy", needed, room);
    }
    libc::strcpy(destination, source)
}

/// `strncpy` always writes `length` bytes, so that is what must fit.
unsafe extern "C" fn copy_bounded_text_checked(
    destination: *mut c_char,
    source: *const c_char,
    length: usize,
    room: usize,
) -> *mut c_char {
    if overflows(length, room) {
        stop_overflow("strncpy", length, room);
    }
    libc::strncpy(destination, source, length)
}

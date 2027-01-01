//! Unit tests for `apple_system::extra` hash tables, checked formatting, and locales.
//!
//! Compiled only under `#[cfg(feature = "own_tests")]` by `super`. Uses `super::attributes`, `super::locale`,
//! `super::vsnprintf_chk`, and `crate::apple_system::libc::overflows`.
//!
//! Main parts, in order: string hash table tests, `_chk` overflow guard tests, and Apple
//! `setlocale` / `with_guest_ctype` tests.

use super::attributes::{hash_create, hash_search};
use super::locale::{ios_setlocale, with_guest_ctype, APPLE_LC_ALL, APPLE_LC_CTYPE};
use super::vsnprintf_chk;
use super::xattr_flags::{encode_name_with_flags, parse_flags, should_preserve};
use std::ffi::CStr;

#[own_test]
fn hash_tables_keep_first_data_unless_replaced() {
    let table = hash_create(0);
    let (key, other) = (c"Swift.Int", c"Swift.String");
    assert_eq!(hash_search(table, key.as_ptr(), 0, 0), 0, "empty table found something");
    assert_ne!(hash_search(table, key.as_ptr(), 11, 0), 0, "insert gave no node");
    assert_eq!(hash_search(table, key.as_ptr(), 0, 0), 11);
    assert_eq!(
        hash_search(table, key.as_ptr(), 22, 0),
        11,
        "a known key took new data without a replace function"
    );
    assert_eq!(hash_search(table, other.as_ptr(), 0, 0), 0);
    static OLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    extern "C" fn replaced(old: usize) {
        OLD.store(old, std::sync::atomic::Ordering::SeqCst);
    }
    assert_eq!(hash_search(table, key.as_ptr(), 33, replaced as usize), 0);
    assert_eq!(OLD.load(std::sync::atomic::Ordering::SeqCst), 11);
    assert_eq!(hash_search(table, key.as_ptr(), 0, 0), 33);
}

/// Apple's _chk calls stop the game only when the size passes the known room.
#[own_test]
fn chk_calls_check_their_room() {
    use crate::apple_system::libc::overflows;
    assert!(!overflows(16, 16));
    assert!(overflows(17, 16), "a size past the room was let through");
    assert!(!overflows(4096, usize::MAX), "an unknown room (~0) stopped the game");
    let mut buffer = [0u8; 8];
    let written = unsafe {
        vsnprintf_chk(
            buffer.as_mut_ptr() as *mut _,
            8,
            0,
            8,
            c"abcdefghij".as_ptr(),
            std::ptr::null(),
        )
    };
    assert_eq!(written, 10);
    assert_eq!(&buffer, b"abcdefg\0");
}

#[own_test]
fn setlocale_uses_apple_categories() {
    let name = |pointer: usize| unsafe {
        CStr::from_ptr(pointer as *const libc::c_char)
            .to_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(name(ios_setlocale(APPLE_LC_ALL, c"".as_ptr())), "C");
    assert_eq!(name(ios_setlocale(APPLE_LC_CTYPE, c"UTF-8".as_ptr())), "UTF-8");
    assert_eq!(name(ios_setlocale(APPLE_LC_ALL, std::ptr::null())), "C/UTF-8/C/C/C/C");
    let host_ctype = || name(unsafe { libc::setlocale(libc::LC_CTYPE, std::ptr::null()) } as usize);
    assert_eq!(host_ctype(), "C", "the system's global locale changed");
    extern "C" {
        fn mbtowc(out: *mut u32, text: *const libc::c_char, length: usize) -> i32;
    }
    let multibyte = || with_guest_ctype(|| unsafe { mbtowc(std::ptr::null_mut(), c"\u{e9}".as_ptr(), 4) });
    assert_eq!(multibyte(), 2, "the game's characters aren't UTF-8");
    assert_eq!(ios_setlocale(4, c"de_DE".as_ptr()), 0, "a missing locale was accepted");
    assert_eq!(name(ios_setlocale(4, std::ptr::null())), "C");
    assert_eq!(name(ios_setlocale(APPLE_LC_ALL, c"C".as_ptr())), "C");
    assert_eq!(host_ctype(), "C");
    assert_eq!(multibyte(), -1, "the game's characters stayed UTF-8 after C");
}

#[own_test]
fn xattr_flag_names_and_intents_round_trip() {
    let encoded = encode_name_with_flags(b"user.example", 0x0001 | 0x0008);
    assert_eq!(encoded, b"user.example#PS");
    let flags = parse_flags(&encoded);
    assert_eq!(flags, 0x0001 | 0x0008);
    assert!(should_preserve(1, flags)); // copy
    assert!(!should_preserve(3, flags)); // share drops NO_EXPORT
    assert!(should_preserve(4, flags)); // sync keeps SYNCABLE
    assert!(!should_preserve(1, parse_flags(b"user.example#N")));
}

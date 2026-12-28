//! Unit tests for `CFNumber` conversions, `CFString` encodings, BOM handling, and byte codecs.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{collections_bridge, encodings,
//! strings}`, `crate::apple::core_data::{collections, string}`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: `CFNumberGetValue` and encoding-table checks, byte-order mark behavior
//! tests, and `CFStringGetBytes`/`CFStringCreateWithBytes` round-trip tests.

use super::collections_bridge::cf_number_get_value;
use super::encodings::{
    cf_string_convert_encoding_to_ns, cf_string_convert_iana_char_set_name_to_encoding, cf_string_get_fastest_encoding,
    cf_string_get_maximum_size_for_encoding, encoded, CF_ASCII, CF_INVALID, CF_ISO_LATIN1, CF_MAC_ROMAN, CF_UTF16,
    CF_UTF16_BE, CF_UTF16_LE, CF_UTF32, CF_UTF8, CF_WINDOWS_LATIN1,
};
use super::strings::{cf_string_create_with_bytes, cf_string_get_bytes};
use super::{cf_encoding, number_get_value, CFRange};
use crate::apple::core_data::{collections, string};

#[own_test]
fn cf_numbers_and_encodings_convert_like_apple() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    let mut out = [0u8; 8];
    unsafe {
        assert!(number_get_value(Some(300), 300.0, 9, out.as_mut_ptr()));
        assert_eq!(i32::from_ne_bytes(out[..4].try_into().unwrap()), 300);
        // 300 overflows a signed byte: clamped to 127 and reported as lossy.
        assert!(!number_get_value(Some(300), 300.0, 1, out.as_mut_ptr()));
        assert_eq!(out[0] as i8, 127);
        assert!(!number_get_value(None, 2.5, 4, out.as_mut_ptr()));
        assert_eq!(i64::from_ne_bytes(out), 2);
        assert!(number_get_value(None, 0.5, 5, out.as_mut_ptr()));
        assert_eq!(f32::from_ne_bytes(out[..4].try_into().unwrap()), 0.5);
        // 2^53+1 has no exact float or double representation: check against the integer itself.
        let odd = (1i64 << 53) + 1;
        assert!(!number_get_value(Some(odd), odd as f64, 5, out.as_mut_ptr()));
        assert!(!number_get_value(Some(odd), odd as f64, 6, out.as_mut_ptr()));
        assert!(!number_get_value(Some(i64::MAX), i64::MAX as f64, 6, out.as_mut_ptr()));
        assert!(number_get_value(
            Some(1 << 40),
            (1i64 << 40) as f64,
            5,
            out.as_mut_ptr()
        ));
    }
    // A double of 2^63 exceeds `i64::MAX`: reported as lossy.
    let mut wide = [0u8; 8];
    assert!(!cf_number_get_value(
        collections::number_float(9_223_372_036_854_775_808.0),
        4,
        wide.as_mut_ptr()
    ));
    assert!(cf_number_get_value(
        collections::number_int(i64::MAX),
        4,
        wide.as_mut_ptr()
    ));
    let sample = string::make("\u{e9}\u{20ac}");
    assert_eq!(encoded(sample, CF_MAC_ROMAN), Some(vec![0x8E, 0xDB]));
    assert_eq!(encoded(sample, CF_WINDOWS_LATIN1), Some(vec![0xE9, 0x80]));
    assert_eq!(encoded(sample, CF_ISO_LATIN1), None);
    assert_eq!(cf_encoding(6), 0x21);
    assert_eq!(cf_encoding(4), CF_UTF8);
    assert_eq!(cf_encoding(0x9400_0100), CF_UTF16_LE);
    assert_eq!(cf_encoding(30), CF_MAC_ROMAN);
    assert_eq!(cf_string_convert_encoding_to_ns(CF_UTF8), 4);
}

/// Verifies byte-order mark emission and parsing match Apple's `CFStringEncodings` rules.
#[own_test]
fn byte_order_marks_follow_apple() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    let text = string::make("hi");
    let all = CFRange { location: 0, length: 2 };
    let mut out = [0xAAu8; 16];
    let mut get = |encoding, room| {
        let mut used = -1isize;
        let converted = cf_string_get_bytes(text, all, encoding, 0, true, out.as_mut_ptr(), room, &mut used);
        (converted, used)
    };
    assert_eq!(get(CF_UTF16, 1), (0, 0), "no room for the mark: nothing");
    assert_eq!(get(CF_UTF32, 3), (0, 0));
    assert_eq!(get(CF_UTF16, 2), (0, 2), "the mark alone");
    assert_eq!(get(CF_UTF16, 5), (1, 4));
    assert_eq!(&out[..4], &[0xFF, 0xFE, b'h', 0]);

    let make = |bytes: &[u8], encoding: u32, external: bool| {
        let made = cf_string_create_with_bytes(0, bytes.as_ptr(), bytes.len() as isize, encoding, external);
        (made != 0).then(|| string::get(made))
    };
    assert_eq!(
        make(&[0xFF, 0xFE, b'h', 0], CF_UTF16, false).as_deref(),
        Some("\u{feff}h"),
        "not external: kept"
    );
    assert_eq!(make(&[0xFF, 0xFE, b'h', 0], CF_UTF16, true).as_deref(), Some("h"));
    assert_eq!(
        make(&[0, b'h'], CF_UTF16, true).as_deref(),
        Some("h"),
        "external, no mark: big-endian"
    );
    assert_eq!(
        make(&[0xFF, 0xFE, b'h', 0], CF_UTF16_LE, true).as_deref(),
        Some("\u{feff}h"),
        "a fixed order keeps it"
    );
    assert_eq!(
        make(&[0xFF, 0xFE, 0, 0, b'h', 0, 0, 0], CF_UTF32, false).as_deref(),
        Some("h")
    );
    assert_eq!(
        make(&[0, 0, 0, b'h'], CF_UTF32, false).as_deref(),
        Some("h"),
        "UTF-32, no mark: big-endian"
    );
    assert_eq!(
        make(&[b'h', 0, b'i'], CF_UTF16, false).as_deref(),
        Some("h"),
        "the odd byte is dropped"
    );
}

/// Verifies `CFStringGetBytes`, `CFStringCreateWithBytes`, max size, IANA lookup, and fast encoding.
#[own_test]
fn cf_string_bytes_convert_like_apple() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    // 'a', e-acute, an emoji (two UTF-16 units), 'b': five UTF-16 units total.
    let text = string::make("a\u{e9}\u{1F600}b");
    let all = CFRange { location: 0, length: 5 };
    let mut out = [0u8; 16];
    let mut used = 0isize;
    let mut get = |range, encoding, loss, external, out: *mut u8, room| {
        let converted = cf_string_get_bytes(text, range, encoding, loss, external, out, room, &mut used);
        (converted, used)
    };
    assert_eq!(get(all, CF_UTF8, 0, false, out.as_mut_ptr(), 16), (5, 8));
    assert_eq!(&out[..8], "a\u{e9}\u{1F600}b".as_bytes());
    assert_eq!(
        get(all, CF_UTF8, 0, false, out.as_mut_ptr(), 4),
        (2, 3),
        "the emoji doesn't fit whole"
    );
    assert_eq!(
        get(all, CF_UTF8, 0, false, std::ptr::null_mut(), 0),
        (5, 8),
        "no buffer: counted only"
    );
    assert_eq!(
        get(all, CF_ISO_LATIN1, 0, false, out.as_mut_ptr(), 16),
        (2, 2),
        "stops at the emoji"
    );
    assert_eq!(get(all, CF_ISO_LATIN1, b'?', false, out.as_mut_ptr(), 16), (5, 4));
    assert_eq!(&out[..4], b"a\xe9?b");
    assert_eq!(
        get(
            CFRange { location: 1, length: 1 },
            CF_MAC_ROMAN,
            0,
            false,
            out.as_mut_ptr(),
            16
        ),
        (1, 1)
    );
    assert_eq!(out[0], 0x8E);
    assert_eq!(
        get(
            CFRange { location: 0, length: 1 },
            CF_UTF16,
            0,
            true,
            out.as_mut_ptr(),
            16
        ),
        (1, 4),
        "a byte-order mark first"
    );
    assert_eq!(&out[..4], &[0xFF, 0xFE, b'a', 0]);
    assert_eq!(
        get(
            CFRange { location: 4, length: 1 },
            CF_UTF16_BE,
            0,
            false,
            out.as_mut_ptr(),
            16
        ),
        (1, 2)
    );
    assert_eq!(&out[..2], &[0, b'b']);

    let make = |bytes: &[u8], encoding: u32, external: bool| {
        let made = cf_string_create_with_bytes(0, bytes.as_ptr(), bytes.len() as isize, encoding, external);
        (made != 0).then(|| string::get(made))
    };
    assert_eq!(
        make(&[0xFE, 0xFF, 0, b'h', 0, b'i'], CF_UTF16, true).as_deref(),
        Some("hi"),
        "a big-endian mark"
    );
    assert_eq!(make(&[b'h', 0, b'i', 0], CF_UTF16_LE, false).as_deref(), Some("hi"));
    assert_eq!(make(&[0x8E], CF_MAC_ROMAN, false).as_deref(), Some("\u{e9}"));
    assert_eq!(make(&[0x80], CF_WINDOWS_LATIN1, false).as_deref(), Some("\u{20ac}"));
    assert_eq!(make(&[0xC3, 0x28], CF_UTF8, false), None, "broken UTF-8 gives NULL");
    assert_eq!(make(&[0xE9], CF_ASCII, false), None, "ASCII has no 0xE9");
    assert_eq!(make(&[], CF_UTF8, false).as_deref(), Some(""));

    let max_size = |encoding| cf_string_get_maximum_size_for_encoding(5, encoding);
    assert_eq!(
        [
            max_size(CF_UTF8),
            max_size(CF_UTF16),
            max_size(CF_UTF32),
            max_size(CF_ASCII)
        ],
        [15, 10, 20, 5]
    );
    let iana = |name: &str| cf_string_convert_iana_char_set_name_to_encoding(string::make(name));
    assert_eq!(
        [
            iana("UTF-8"),
            iana("utf-16be"),
            iana("ISO-8859-1"),
            iana("macintosh"),
            iana("windows-1252")
        ],
        [CF_UTF8, CF_UTF16_BE, CF_ISO_LATIN1, CF_MAC_ROMAN, CF_WINDOWS_LATIN1]
    );
    assert_eq!(iana("no-such-set"), CF_INVALID);
    assert_eq!(cf_string_get_fastest_encoding(string::make("plain")), CF_ASCII);
    assert_eq!(cf_string_get_fastest_encoding(text), CF_UTF16);
}

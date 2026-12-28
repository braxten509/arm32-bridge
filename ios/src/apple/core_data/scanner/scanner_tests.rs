//! Unit tests for `Scanner` text parsing and `Set` character-set trimming and matching.
//!
//! Used by `cargo test` via `super::scanner_tests`. Exercises pure-Rust scanner progression,
//! numeric/hex/string scanning, and Unicode character-set formulas.
//!
//! Uses `super::{trim, Builtin, Scanner, Set}`.
//!
//! Main parts, in order: `scanner_reads_like_ios` and `character_sets_trim_and_match`.

use super::{trim, Builtin, Scanner, Set};

#[own_test]
fn scanner_reads_like_ios() {
    // The receipt-check pattern: skip to a key, read past it, read a number.
    let mut receipt = Scanner::new("{\"receipt\":{}, \"status\": 21007}");
    assert_eq!(
        receipt.scan_up_to_string("\"status\":").as_deref(),
        Some("{\"receipt\":{}, ")
    );
    assert_eq!(receipt.scan_string("\"STATUS\":").as_deref(), Some("\"status\":"));
    assert_eq!(receipt.scan_integer(), Some(21007));
    assert_eq!(receipt.scan_string("}").as_deref(), Some("}"));
    assert!(receipt.at_end());
    // Nothing to scan up to: NO, and the place stays.
    let mut key_value = Scanner::new("key=value");
    assert_eq!(key_value.scan_up_to_string("key"), None);
    assert_eq!(key_value.location, 0);
    assert_eq!(key_value.scan_integer(), None);
    let mut numbers = Scanner::new("  -12.5e2x 0x1F ff");
    assert_eq!(numbers.scan_double(), Some(-1250.0));
    assert_eq!(numbers.scan_string("x").as_deref(), Some("x"));
    assert_eq!(numbers.scan_hex(), Some(0x1F));
    assert_eq!(numbers.scan_hex(), Some(0xFF));
    let mut runs = Scanner::new("abc123def");
    let digits = Set::Builtin(Builtin::DecimalDigit);
    assert_eq!(runs.scan_characters(&digits, false).as_deref(), Some("abc"));
    assert_eq!(runs.scan_characters(&digits, true).as_deref(), Some("123"));
}

#[own_test]
fn character_sets_trim_and_match() {
    let units: Vec<u16> = "<ab cd>".encode_utf16().collect();
    assert_eq!(String::from_utf16_lossy(&trim(&units, &Set::of_text("<>"))), "ab cd");
    let whitespace = Set::Builtin(Builtin::WhitespaceAndNewline);
    let units: Vec<u16> = " \t\nhi\u{3000}".encode_utf16().collect();
    assert_eq!(String::from_utf16_lossy(&trim(&units, &whitespace)), "hi");
    let letters_but_x = Set::Intersection(vec![
        Set::Builtin(Builtin::Letter),
        Set::Not(Box::new(Set::of_text("x"))),
    ]);
    assert!(
        letters_but_x.contains('é' as u32)
            && !letters_but_x.contains('x' as u32)
            && !letters_but_x.contains('1' as u32)
    );
    assert!(
        Set::Builtin(Builtin::Punctuation).contains('!' as u32)
            && !Set::Builtin(Builtin::Punctuation).contains('+' as u32)
    );
}

//! Unit tests for `NSString` encoding, trimming, formatting, searching, paths, and line walks.
//!
//! Used by `cargo test` via `super::string_tests`. Verifies Apple-compatible string behavior after
//! `crate::loader::run::setup` registers the Objective-C runtime and Foundation classes.
//!
//! Uses `super` helpers, `crate::apple::core_data::collections`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: encoding test, trimming and boolean parsing, format specifiers,
//! capitalization, range searching, path helpers, and padding/replacing/line enumeration.

use std::sync::{Mutex, Once};

use super::encoding::decode;
use super::{encode, format_object, get, make, set, units, Range};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{self, class_named, imp_for, responds, sel, send, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::run;

/// Checks that iOS's default C string encoding is Mac Roman (30) and single-byte tables round-trip.
#[own_test]
fn mac_roman_is_the_default_cstring_encoding() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = class_named("NSString");
    assert_eq!(send(class, "defaultCStringEncoding", &[]), 30);
    assert_eq!(decode(&[b'c', 0x8E, 0xDB], 30), Some("cé€".encode_utf16().collect()));
    assert_eq!(
        encode(&"cé€✓".encode_utf16().collect::<Vec<_>>(), 30),
        [b'c', 0x8E, 0xDB, b'?']
    );
    assert_eq!(decode(&[0x80, 0xE9], 12), Some("€é".encode_utf16().collect()));
    assert_eq!(encode(&"€é".encode_utf16().collect::<Vec<_>>(), 12), [0x80, 0xE9]);
}

/// Checks character-set trimming and `boolValue` handling of signs and leading zeros.
#[own_test]
fn apple_trimming_uses_the_set_and_bool_value_skips_sign_and_zeros() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let set_class = class_named("NSCharacterSet");
    let quotes = send(set_class, "characterSetWithCharactersInString:", &[make("\"")]);
    assert_eq!(
        get(send(make("\"a\" "), "stringByTrimmingCharactersInSet:", &[quotes])),
        "a\" "
    );
    let spaces = send(set_class, "whitespaceCharacterSet", &[]);
    assert_eq!(
        get(send(make(" a\n"), "stringByTrimmingCharactersInSet:", &[spaces])),
        "a\n",
        "whitespace keeps line ends"
    );
    let truth = |text: &str| send(make(text), "boolValue", &[]) & 0xFF;
    assert_eq!(
        [
            truth("-1"),
            truth("01"),
            truth(" +7"),
            truth("00"),
            truth("no"),
            truth("yes")
        ],
        [1, 1, 1, 0, 0, 1]
    );
    // The string's own UTF-16 units stay, a lone surrogate too.
    let lone = make("");
    set(lone, vec![0x20, 0xd800, 0x78, 0x20]);
    assert_eq!(
        units(send(lone, "stringByTrimmingCharactersInSet:", &[spaces])),
        [0xd800, 0x78]
    );
}

/// Checks `%C` (unichar) and `%S` (UTF-16 string) formatting in `format_object`.
#[own_test]
fn apple_format_reads_unichar_text() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let raw_units: Vec<u16> = "hé✓\0".encode_utf16().collect();
    let slots = [0xE9u64, raw_units.as_ptr() as u64];
    assert_eq!(format_object(make("[%C][%S]"), slots.as_ptr()), "[é][hé✓]");
}

/// Checks that `-capitalizedString` capitalizes every run of letters, as Apple does.
#[own_test]
fn capitalized_string_starts_each_word_upper_case() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let text = make("hELLO wORLD\tfoo-bar\nsuccess 1st");
    assert!(
        responds(text, "capitalizedString"),
        "-[NSString capitalizedString] is missing"
    );
    let result = send(text, "capitalizedString", &[]);
    assert_eq!(get(result), "Hello World\tFoo-Bar\nSuccess 1St");
}

/// Checks `-rangeOfString:options:` and `-rangeOfString:options:range:` search flags and bounds.
#[own_test]
fn range_of_string_with_options_and_range() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    type Find = extern "C" fn(Id, Sel, Id, usize) -> Range;
    type FindIn = extern "C" fn(Id, Sel, Id, usize, Range) -> Range;
    let lookup_method =
        |name: &str| imp_for(make("x"), sel(name)).unwrap_or_else(|| panic!("-[NSString {name}] is missing"));
    let find: Find = unsafe { std::mem::transmute(lookup_method("rangeOfString:options:")) };
    let find_in: FindIn = unsafe { std::mem::transmute(lookup_method("rangeOfString:options:range:")) };
    let range_pair = |range: Range| (range.location as isize, range.length);
    let (text, selector) = (make("Spell=spell=SPELL"), sel("rangeOfString:options:"));
    let not_found = (isize::MAX, 0);
    assert_eq!(
        range_pair(find(text, selector, make("spell"), 0)),
        (6, 5),
        "plain search is case-sensitive"
    );
    assert_eq!(
        range_pair(find(text, selector, make("spell"), 1)),
        (0, 5),
        "case-insensitive"
    );
    assert_eq!(
        range_pair(find(text, selector, make("spell"), 1 | 4)),
        (12, 5),
        "backwards finds the last one"
    );
    assert_eq!(
        range_pair(find(text, selector, make("spell"), 8)),
        not_found,
        "anchored: only at the start"
    );
    assert_eq!(
        range_pair(find(text, selector, make("SPELL"), 4 | 8)),
        (12, 5),
        "anchored backwards: only at the end"
    );
    assert_eq!(
        range_pair(find(text, selector, make(""), 0)),
        not_found,
        "an empty string is never found"
    );
    assert_eq!(
        range_pair(find_in(
            text,
            selector,
            make("spell"),
            1,
            Range { location: 1, length: 9 }
        )),
        not_found,
        "the match must fit the range"
    );
    assert_eq!(
        range_pair(find_in(
            text,
            selector,
            make("spell"),
            1,
            Range {
                location: 1,
                length: 10
            }
        )),
        (6, 5)
    );
}

/// Checks that paths starting with `/` or `~` report as absolute.
#[own_test]
fn paths_from_the_root_or_home_are_absolute() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let absolute = |path: &str| send(make(path), "isAbsolutePath", &[]) as u8 != 0;
    assert_eq!(
        [absolute("/a/b.tmx"), absolute("~/a"), absolute("a/b.tmx"), absolute("")],
        [true, true, false, false]
    );
}

/// Checks that `+pathWithComponents:` reverses `-pathComponents` and cleans slashes.
#[own_test]
fn path_with_components_joins_what_path_components_splits() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = class_named("NSString");
    let join = |parts: &[&str]| {
        let items: Vec<Id> = parts.iter().map(|part| make(part)).collect();
        get(send(class, "pathWithComponents:", &[collections::array_from(&items)]))
    };
    assert_eq!(join(&["/", "tmp", "scratch.tiff"]), "/tmp/scratch.tiff");
    assert_eq!(join(&["Sounds", "hit.caf"]), "Sounds/hit.caf");
    assert_eq!(join(&["a", "", "b/"]), "a/b");
    assert_eq!(join(&[]), "");
    assert_eq!(join(&["/"]), "/");
    let split = send(make("/x/y.png"), "pathComponents", &[]);
    assert_eq!(get(send(class, "pathWithComponents:", &[split])), "/x/y.png");
}

/// Checks string padding, range replacement, and line enumeration across line-break styles.
#[own_test]
fn padding_replacing_and_lines() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    assert_eq!(
        get(runtime::send(
            make("ab"),
            "stringByPaddingToLength:withString:startingAtIndex:",
            &[7, make("123"), 1]
        )),
        "ab23123"
    );
    assert_eq!(
        get(runtime::send(
            make("abcdef"),
            "stringByPaddingToLength:withString:startingAtIndex:",
            &[3, make("."), 0]
        )),
        "abc"
    );
    let implementation =
        imp_for(make("x"), sel("stringByReplacingCharactersInRange:withString:")).expect("replacing is missing");
    let replace: extern "C" fn(Id, Sel, Range, Id) -> Id = unsafe { std::mem::transmute(implementation) };
    assert_eq!(
        get(replace(
            make("Spellcraft"),
            0,
            Range { location: 5, length: 5 },
            make("book")
        )),
        "Spellbook"
    );
    extern "C" fn record_line(block: usize, line: Id, _stop: *mut u8) {
        unsafe {
            (*((block + 32) as *const Mutex<Vec<String>>))
                .lock()
                .unwrap()
                .push(get(line))
        };
    }
    #[repr(C)]
    struct LineBlock {
        header: BlockHeader,
        lines: Mutex<Vec<String>>,
    }
    let descriptor: [usize; 4] = [0, std::mem::size_of::<LineBlock>(), 0, 0];
    let block = LineBlock {
        header: BlockHeader {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: record_line as usize,
            descriptor: &descriptor,
        },
        lines: Mutex::new(Vec::new()),
    };
    send(
        make("one\r\ntwo\n\nthree\rfour\n"),
        "enumerateLinesUsingBlock:",
        &[&block as *const LineBlock as usize],
    );
    assert_eq!(*block.lines.lock().unwrap(), ["one", "two", "", "three", "four"]);
}

/// `NSMutableString` supports inserting, deleting, replacing ranges, and optioned replacement.
#[own_test]
fn mutable_string_insert_delete_and_replace_work() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let mutable = send(make("door.png"), "mutableCopy", &[]);
    send(mutable, "insertString:atIndex:", &[make("_01"), 4]);
    assert_eq!(get(mutable), "door_01.png");

    let delete: extern "C" fn(Id, Sel, Range) =
        unsafe { std::mem::transmute(imp_for(mutable, sel("deleteCharactersInRange:")).expect("delete missing")) };
    delete(
        mutable,
        sel("deleteCharactersInRange:"),
        Range { location: 4, length: 1 },
    );
    assert_eq!(get(mutable), "door01.png");

    let replace_range: extern "C" fn(Id, Sel, Range, Id) = unsafe {
        std::mem::transmute(imp_for(mutable, sel("replaceCharactersInRange:withString:")).expect("replace missing"))
    };
    replace_range(
        mutable,
        sel("replaceCharactersInRange:withString:"),
        Range { location: 4, length: 2 },
        make("12"),
    );
    assert_eq!(get(mutable), "door12.png");

    let replace_all: extern "C" fn(Id, Sel, Id, Id, usize, Range) -> usize = unsafe {
        std::mem::transmute(
            imp_for(mutable, sel("replaceOccurrencesOfString:withString:options:range:"))
                .expect("replaceOccurrences missing"),
        )
    };
    let count = replace_all(
        mutable,
        sel("replaceOccurrencesOfString:withString:options:range:"),
        make("O"),
        make("a"),
        1,
        Range { location: 0, length: 4 },
    );
    assert_eq!(count, 2);
    assert_eq!(get(mutable), "daar12.png");

    let immutable_replace: extern "C" fn(Id, Sel, Id, Id, usize, Range) -> Id = unsafe {
        std::mem::transmute(
            imp_for(
                make("aaa"),
                sel("stringByReplacingOccurrencesOfString:withString:options:range:"),
            )
            .expect("immutable replaceOccurrences missing"),
        )
    };
    let result = immutable_replace(
        make("aaa"),
        sel("stringByReplacingOccurrencesOfString:withString:options:range:"),
        make("aa"),
        make("b"),
        4,
        Range { location: 0, length: 3 },
    );
    assert_eq!(get(result), "ab");
}

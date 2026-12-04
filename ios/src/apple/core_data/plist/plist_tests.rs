//! Unit tests for property list parsing, XML/binary round-trips, and `NSPropertyListSerialization`.
//!
//! Run under `cargo test` alongside `super`. Uses `super`, sibling `collections`, `data`, and
//! `string`, `apple::services::extras`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: round-trip tests for `NSPropertyListSerialization`, strict OpenStep vs
//! `.strings` parsing tests, invalid-graph rejection tests, and exact date/number preservation tests.

use super::super::{collections, data, string};
use super::serialization::{BINARY_FORMAT, XML_FORMAT};
use super::{from_object, parse, parse_strings, to_binary, to_object, to_xml, Value};
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::run;

/// Verifies round-trip encoding and decoding through both modern and legacy plist selectors.
#[test]
fn property_lists_turn_into_data_and_back() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSPropertyListSerialization");
    let hero = collections::dictionary_from(&[
        (string::make("name"), string::make("Bob")),
        (string::make("level"), collections::number_int(3)),
        (
            string::make("items"),
            collections::array_from(&[string::make("sword"), collections::number_float(1.5)]),
        ),
    ]);
    assert!(runtime::send(class, "propertyList:isValidForFormat:", &[hero, XML_FORMAT]) & 0xFF != 0);
    let mut error: Id = 0;
    let encoded_data = runtime::send(
        class,
        "dataWithPropertyList:format:options:error:",
        &[hero, BINARY_FORMAT, 0, &mut error as *mut Id as usize],
    );
    assert!(encoded_data != 0 && error == 0, "written");
    let mut format = 0usize;
    let back = runtime::send(
        class,
        "propertyListWithData:options:format:error:",
        &[
            encoded_data,
            0,
            &mut format as *mut usize as usize,
            &mut error as *mut Id as usize,
        ],
    );
    assert!(
        runtime::send(back, "isEqual:", &[hero]) & 0xFF != 0,
        "read back the same: {}",
        string::describe(back)
    );
    assert!(format == XML_FORMAT || format == BINARY_FORMAT);

    let mut description: Id = 0;
    let old_data = runtime::send(
        class,
        "dataFromPropertyList:format:errorDescription:",
        &[hero, XML_FORMAT, &mut description as *mut Id as usize],
    );
    let back = runtime::send(
        class,
        "propertyListFromData:mutabilityOption:format:errorDescription:",
        &[old_data, 0, 0, &mut description as *mut Id as usize],
    );
    assert!(runtime::send(back, "isEqual:", &[hero]) & 0xFF != 0);
    assert_eq!(description, 0);

    // The format asked for is the one written (OpenStep, 1, can't be written).
    let written = |requested_format: usize| {
        let mut write_error: Id = 0;
        let output_data = runtime::send(
            class,
            "dataWithPropertyList:format:options:error:",
            &[hero, requested_format, 0, &mut write_error as *mut Id as usize],
        );
        (
            if output_data == 0 {
                Vec::new()
            } else {
                data::bytes(output_data)
            },
            write_error,
        )
    };
    assert!(written(BINARY_FORMAT).0.starts_with(b"bplist00"), "binary asked for");
    assert!(written(XML_FORMAT).0.starts_with(b"<?xml"));
    let (nothing, refused) = written(1);
    assert!(nothing.is_empty() && refused != 0, "OpenStep: an error, not XML");

    let junk = data::make(b"not a list");
    let back = runtime::send(
        class,
        "propertyListWithData:options:format:error:",
        &[junk, 0, 0, &mut error as *mut Id as usize],
    );
    assert_eq!(back, 0);
    assert!(error != 0, "an error for data that isn't a list");
}

/// Plain parsing rejects empty/comment/bare text while `.strings` parsing accepts lenient tables.
#[test]
fn plain_property_list_parsing_refuses_non_list_text() {
    assert!(parse(b"").is_none(), "empty text");
    assert!(parse(b"/* nothing */\n").is_none(), "comments alone");
    assert!(parse(b"stray").is_none(), "a bare word");
    assert!(matches!(parse(b"{ key = value; }"), Some(Value::Dict(entries)) if entries.len() == 1));
    assert!(matches!(parse(b"( one, two )"), Some(Value::Array(items)) if items.len() == 2));
    // .strings tables still load leniently, an empty one as an empty table.
    assert!(matches!(parse_strings(b""), Some(Value::Dict(entries)) if entries.is_empty()));
    assert!(
        matches!(parse_strings(b"\"key\";"), Some(Value::Dict(entries)) if entries.len() == 1 && entries[0].0 == "key")
    );
}

/// Rejects an entire graph when any nested value or dictionary key is not a valid plist type.
#[test]
fn apple_lists_with_invalid_value_inside_are_refused_whole() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let thing = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    let one = runtime::send(runtime::class_named("NSNumber"), "numberWithInt:", &[1]);
    let fine = string::make("fine");
    let inner = collections::array_from(&[fine, thing]);
    assert!(from_object(inner).is_none(), "an array with an object");
    assert!(
        from_object(collections::dictionary_from(&[(string::make("k"), inner)])).is_none(),
        "nested"
    );
    assert!(
        from_object(collections::dictionary_from(&[(one, fine)])).is_none(),
        "a number key"
    );
    assert!(from_object(collections::dictionary_from(&[(string::make("k"), fine)])).is_some());
    let path = std::env::temp_dir().join(format!("apple-plist-refused-{}.plist", std::process::id()));
    let written = runtime::send(
        inner,
        "writeToFile:atomically:",
        &[string::make(path.to_str().unwrap()), 1],
    ) & 0xFF;
    assert_eq!(written, 0);
    assert!(!path.exists());
}

/// Saves and reloads `NSDate` values faithfully across both XML and binary property lists.
#[test]
fn apple_dates_save_and_load_as_dates() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let when = 815_000_000.5;
    let saved = from_object(collections::array_from(&[extras::date(when)]));
    assert!(
        matches!(&saved, Some(Value::Array(items)) if matches!(items[..], [Value::Date(seconds)] if seconds == when)),
        "{saved:?}"
    );
    let xml = to_xml(saved.as_ref().unwrap());
    assert!(xml.contains("<date>2026-10-29T20:53:20Z</date>"), "{xml}");
    for bytes in [xml.into_bytes(), to_binary(saved.as_ref().unwrap())] {
        let back = to_object(&parse(&bytes).unwrap());
        let date = collections::array_items(back)[0];
        let is_date = runtime::send(date, "isKindOfClass:", &[runtime::class_named("NSDate")]) & 0xFF != 0;
        assert!(is_date, "{}", string::describe(date));
        assert_eq!(extras::date_value(date).floor(), when.floor());
    }
}

/// Preserves exact integer, float, and boolean kinds through XML and binary property lists.
#[test]
fn numbers_keep_their_exact_values_and_kinds() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSPropertyListSerialization");
    let big = 9_007_199_254_740_993i64;
    let list = collections::array_from(&[
        collections::number_int(big),
        collections::number_int(-5),
        collections::number_float(2.0),
        collections::number_bool(true),
    ]);
    for format in [XML_FORMAT, BINARY_FORMAT] {
        let mut error: Id = 0;
        let encoded_data = runtime::send(
            class,
            "dataWithPropertyList:format:options:error:",
            &[list, format, 0, &mut error as *mut Id as usize],
        );
        let back = runtime::send(
            class,
            "propertyListWithData:options:format:error:",
            &[encoded_data, 0, 0, &mut error as *mut Id as usize],
        );
        let items = collections::array_items(back);
        assert_eq!(
            (
                collections::number_as_i64(items[0]),
                collections::number_as_i64(items[1])
            ),
            (big, -5),
            "format {format}"
        );
        assert!(
            collections::number_is_float(items[2]) && collections::number_as_f64(items[2]) == 2.0,
            "format {format}: a double stays one"
        );
        assert!(
            collections::number_is_bool(items[3]) && collections::number_as_i64(items[3]) == 1,
            "format {format}: a boolean stays one"
        );
    }
}

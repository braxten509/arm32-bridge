//! Unit tests for predicate format parsing, KVC evaluation, array filtering, and sorting.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{accessors, from_format, matches,
//! KEY_PATH_TYPE}`, `crate::apple::core_data::{collections, exception, string}`,
//! `crate::apple_objects::runtime`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: test runtime/object helpers, predicate format parsing/evaluation and
//! sort-descriptor checks, and abstract-predicate exception checks.

use super::accessors::predicate_text;
use super::{from_format, matches, KEY_PATH_TYPE};
use crate::apple::core_data::{collections, exception, string};
use crate::apple_objects::runtime::{self, Id};

fn ready() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

fn make_string(text: &str) -> Id {
    string::make(text)
}

fn make_dictionary(pairs: &[(&str, Id)]) -> Id {
    collections::dictionary_from(
        &pairs
            .iter()
            .map(|(key, value)| (make_string(key), *value))
            .collect::<Vec<_>>(),
    )
}

/// Verifies predicate formats, `%K`/`%@`/`%d` arguments, KVC evaluation, filtering, and sorting.
#[own_test]
fn predicate_formats_parse_and_evaluate() {
    ready();
    let make_number = collections::number_int;
    let hero = make_dictionary(&[
        ("name", make_string("Siris")),
        ("level", make_number(7)),
        ("gold", collections::number_float(12.5)),
        ("pet", make_dictionary(&[("kind", make_string("Dragon"))])),
        (
            "tags",
            collections::array_from(&[make_string("fire"), make_string("earth")]),
        ),
    ]);
    let check = |format: &str, arguments: &[u64], want: bool| {
        let predicate_id = from_format(format, arguments.as_ptr());
        assert_ne!(predicate_id, 0, "{format} did not parse");
        assert_eq!(
            matches(predicate_id, hero),
            want,
            "{format} (read back as {})",
            predicate_text(predicate_id)
        );
    };
    check("level == 7", &[], true);
    check("level = 8", &[], false);
    check("level >= 7 AND gold < 13", &[], true);
    check("level > 7 OR name == 'Siris'", &[], true);
    check("NOT (level == 7)", &[], false);
    check("!(level != 7)", &[], true);
    check(
        "%K == %@",
        &[make_string("name") as u64, make_string("Siris") as u64],
        true,
    );
    check("%K > %d", &[make_string("level") as u64, (-3i32) as u32 as u64], true);
    check("gold BETWEEN {10, 20}", &[], true);
    check("pet.kind BEGINSWITH[c] 'dra'", &[], true);
    check("pet.kind BEGINSWITH 'dra'", &[], false);
    check("name LIKE 'S*s'", &[], true);
    check("name MATCHES '[A-Z][a-z]+'", &[], true);
    check("name IN {'Ana', 'Siris'}", &[], true);
    check("tags CONTAINS 'fire'", &[], true);
    check("ANY tags ENDSWITH 'rth'", &[], true);
    check("ALL tags ENDSWITH 'rth'", &[], false);
    check("NONE tags == 'water'", &[], true);
    check("missing == nil", &[], true);
    check("TRUEPREDICATE", &[], true);
    check("SELF.level < 10.5", &[], true);
    check("tags[LAST] == 'earth' AND tags[SIZE] == 2", &[], true);
    check("SELF['pet']['kind'] == 'Dragon'", &[], true);
    check("level + 1 << 2 == 32 AND level & 3 == 3", &[], true);
    assert_eq!(from_format("level ==", [].as_ptr()), 0, "a broken format gives nil");

    // Verify comparison and compound sub-expressions read back through Objective-C getters.
    let predicate_id = from_format("level > 3 AND name == %@", [make_string("x") as u64].as_ptr());
    let parts = collections::array_items(runtime::send(predicate_id, "subpredicates", &[]));
    assert_eq!(parts.len(), 2);
    let left = runtime::send(parts[0], "leftExpression", &[]);
    assert_eq!(runtime::send(left, "expressionType", &[]), KEY_PATH_TYPE);
    let right = runtime::send(parts[1], "rightExpression", &[]);
    assert_eq!(string::get(runtime::send(right, "constantValue", &[])), "x");

    // Verify filtering and multi-key sorting (descending level, then ascending name).
    let people = [("b", 2), ("a", 2), ("c", 9), ("d", 1)]
        .map(|(name, level)| make_dictionary(&[("name", make_string(name)), ("level", make_number(level))]));
    let list = collections::array_from(&people);
    let over = runtime::send(
        list,
        "filteredArrayUsingPredicate:",
        &[from_format("level >= 2", [].as_ptr())],
    );
    assert_eq!(collections::array_items(over).len(), 3);
    let by_level = runtime::send(
        runtime::class_named("NSSortDescriptor"),
        "sortDescriptorWithKey:ascending:",
        &[make_string("level"), 0],
    );
    let by_name = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSSortDescriptor")),
        "initWithKey:ascending:",
        &[make_string("name"), 1],
    );
    let sorted = runtime::send(
        list,
        "sortedArrayUsingDescriptors:",
        &[collections::array_from(&[by_level, by_name])],
    );
    let names: Vec<String> = collections::array_items(sorted)
        .into_iter()
        .map(|entry| string::get(collections::dictionary_get(entry, make_string("name"))))
        .collect();
    assert_eq!(names, ["c", "a", "b", "d"]);
    let mutable = runtime::send(list, "mutableCopy", &[]);
    runtime::send(mutable, "sortUsingDescriptors:", &[collections::array_from(&[by_name])]);
    assert_eq!(
        string::get(collections::dictionary_get(
            collections::array_items(mutable)[0],
            make_string("name")
        )),
        "a"
    );
}

/// Verifies an uninitialized `NSPredicate` returns `NO` and raises `NSInvalidArgumentException`.
#[own_test]
fn uninitialised_predicate_raises() {
    ready();
    let bare = runtime::send(runtime::class_named("NSPredicate"), "alloc", &[]);
    let (answer, raised) = exception::catching(|| runtime::send(bare, "evaluateWithObject:", &[make_string("x")]));
    assert_eq!(answer & 0xFF, 0);
    let raised = raised.expect("evaluating it raised nothing");
    assert_eq!(
        string::get(runtime::send(raised, "name", &[])),
        "NSInvalidArgumentException"
    );
}

//! Unit tests for `NSIndexSet`, range-based collection edits, and Apple `CFBasicHash` order.
//!
//! Used by `cargo test` via `super::index_and_hash_tests`. Verifies coalesced index ranges,
//! block enumeration, dictionary key sorting, `.strings` formatting, `__CFStringHash`,
//! `__CFNumberHash`, and `CFBasicHash` bucket enumeration order.
//!
//! Uses `super` collection helpers, `crate::apple::core_data::string`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::run::setup`.
//!
//! Main parts, in order: index-set and collection edit tests, huge-range index-set test,
//! `CFString`/`CFNumber` hash tests, and `CFBasicHash` dictionary/set enumeration order test.

use std::sync::{Mutex, Once};

use super::{array_from, array_items, dictionary_from, dictionary_get, number_as_i64, number_float, number_int};
use crate::apple::core_data::string::{self, Range};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::run;

/// Checks `NSIndexSet` enumeration, array range/index removals, key sorting, and `.strings` format.
#[own_test]
fn index_sets_and_collection_edits() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    let indexes = runtime::send(runtime::class_named("NSMutableIndexSet"), "indexSet", &[]);
    for i in [5, 1, 3, 1] {
        runtime::send(indexes, "addIndex:", &[i]);
    }
    runtime::send(indexes, "removeIndex:", &[3]);
    assert_eq!(runtime::send(indexes, "count", &[]), 2);
    extern "C" fn record_index(block: usize, index: usize, _stop: *mut u8) {
        unsafe {
            (*((block + 32) as *const Mutex<Vec<usize>>))
                .lock()
                .unwrap()
                .push(index)
        };
    }
    #[repr(C)]
    struct IndexBlock {
        header: BlockHeader,
        seen: Mutex<Vec<usize>>,
    }
    let descriptor: [usize; 4] = [0, std::mem::size_of::<IndexBlock>(), 0, 0];
    let block = IndexBlock {
        header: BlockHeader {
            isa: 0,
            flags: 1 << 28,
            reserved: 0,
            invoke: record_index as usize,
            descriptor: &descriptor,
        },
        seen: Mutex::new(Vec::new()),
    };
    runtime::send(
        indexes,
        "enumerateIndexesUsingBlock:",
        &[&block as *const IndexBlock as usize],
    );
    assert_eq!(*block.seen.lock().unwrap(), [1, 5]);

    let list = runtime::send(
        array_from(&[
            make_text("a"),
            make_text("b"),
            make_text("c"),
            make_text("d"),
            make_text("e"),
            make_text("f"),
        ]),
        "mutableCopy",
        &[],
    );
    runtime::send(list, "removeObjectsAtIndexes:", &[indexes]);
    let remove_range: extern "C" fn(Id, Sel, Range) =
        unsafe { std::mem::transmute(runtime::imp_for(list, runtime::sel("removeObjectsInRange:")).unwrap()) };
    remove_range(list, 0, Range { location: 1, length: 2 });
    let left: Vec<String> = array_items(list).into_iter().map(string::get).collect();
    assert_eq!(left, ["a", "e"]);
    runtime::send(list, "setArray:", &[array_from(&[make_text("x")])]);
    assert_eq!(array_items(list).len(), 1);
    let copied = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSArray")),
        "initWithArray:copyItems:",
        &[list, 1],
    );
    assert_eq!(string::get(array_items(copied)[0]), "x");

    let keys = array_from(&[make_text("low"), make_text("high"), make_text("mid")]);
    let dictionary = runtime::send(
        runtime::class_named("NSDictionary"),
        "dictionaryWithObjects:forKeys:",
        &[array_from(&[number_int(1), number_int(9), number_int(5)]), keys],
    );
    assert_eq!(number_as_i64(dictionary_get(dictionary, make_text("mid"))), 5);
    let sorted = runtime::send(
        dictionary,
        "keysSortedByValueUsingSelector:",
        &[runtime::sel("compare:")],
    );
    let order: Vec<String> = array_items(sorted).into_iter().map(string::get).collect();
    assert_eq!(order, ["low", "mid", "high"]);
    let text = string::get(runtime::send(
        dictionary_from(&[(make_text("k"), make_text("v \"q\""))]),
        "descriptionInStringsFileFormat",
        &[],
    ));
    assert_eq!(text, "\"k\" = \"v \\\"q\\\"\";\n");
}

/// Checks that `NSIndexSet` splits and merges huge ranges without allocating per index.
#[own_test]
fn index_sets_hold_huge_ranges() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSMutableIndexSet");
    let with_range: extern "C" fn(Class, Sel, Range) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(class, runtime::sel("indexSetWithIndexesInRange:")).unwrap()) };
    let huge = 1usize << 40;
    let set = with_range(
        class,
        0,
        Range {
            location: 5,
            length: huge,
        },
    );
    assert_eq!(runtime::send(set, "count", &[]), huge);
    assert_eq!(runtime::send(set, "lastIndex", &[]), 5 + huge - 1);
    let edit = |name: &str, location: usize, length: usize| {
        let handler: extern "C" fn(Id, Sel, Range) =
            unsafe { std::mem::transmute(runtime::imp_for(set, runtime::sel(name)).unwrap()) };
        handler(set, 0, Range { location, length });
    };
    edit("removeIndexesInRange:", 10, 5);
    assert_eq!(runtime::send(set, "count", &[]), huge - 5);
    assert_eq!(runtime::send(set, "containsIndex:", &[12]) & 0xFF, 0);
    assert_eq!(runtime::send(set, "indexGreaterThanIndex:", &[9]), 15);
    assert_eq!(runtime::send(set, "indexLessThanIndex:", &[15]), 9);
    edit("addIndexesInRange:", 12, 1);
    runtime::send(set, "addIndex:", &[4]);
    assert_eq!(runtime::send(set, "firstIndex", &[]), 4);
    let text = string::get(runtime::send(set, "description", &[]));
    assert!(text.contains("in 3 ranges") && text.contains("(4-9 12 15-"), "{text}");
    edit("removeIndexesInRange:", 0, usize::MAX);
    assert_eq!(runtime::send(set, "count", &[]), 0);
    assert_eq!(runtime::send(set, "firstIndex", &[]), isize::MAX as usize);
}

/// Checks that `-[NSString hash]` matches Apple's `__CFStringHash` for short and >96-unit strings.
#[own_test]
fn string_hashes_are_apples_cfstring_hashes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let hash = |text: &str| runtime::send(string::make(text), "hash", &[]) as u32;
    assert_eq!(hash("a"), 1062);
    assert_eq!(hash("d"), 1071);
    assert_eq!(hash("hello"), 2741432633);
    // Over 96 characters, Apple hashes only the first 32, middle 32, and last 32 units.
    assert_eq!(hash(&"a".repeat(97)), 1518140995);
}

/// Checks that `-[NSNumber hash]` matches Apple's `__CFNumberHash` for integers and floats.
#[own_test]
fn number_hashes_are_apples_cfnumber_hashes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let hash = |number: Id| runtime::send(number, "hash", &[]) as u64;
    assert_eq!(hash(number_int(1)), 2_654_435_761);
    assert_eq!(hash(number_int(-1)), 2_654_435_761);
    // Apple's simulator tells this as -9223372031545904286.
    assert_eq!(hash(number_float(1.5)), 9_223_372_042_163_647_330);
}

/// Checks that dictionaries and sets enumerate in Apple `CFBasicHash` bucket order across resizes.
#[own_test]
fn dictionaries_enumerate_in_cfbasichash_bucket_order() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let table = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    for key in ["a", "b", "c", "d", "e"] {
        runtime::send(table, "setObject:forKey:", &[string::make(key), string::make(key)]);
    }
    let keys: Vec<String> = array_items(runtime::send(table, "allKeys", &[]))
        .into_iter()
        .map(string::get)
        .collect();
    assert_eq!(keys, ["d", "b", "e", "c", "a"]);
    // A 7-bucket table holds 6 entries; the 7th grows it to 13 buckets, shifting bucket order.
    for key in ["f", "g"] {
        runtime::send(table, "setObject:forKey:", &[string::make(key), string::make(key)]);
    }
    let keys: Vec<String> = array_items(runtime::send(table, "allKeys", &[]))
        .into_iter()
        .map(string::get)
        .collect();
    assert_eq!(keys, ["g", "c", "d", "e", "a", "f", "b"]);
    let set = runtime::send(
        runtime::class_named("NSSet"),
        "setWithArray:",
        &[array_from(&["a", "b", "c", "d", "e"].map(string::make))],
    );
    let ordered: Vec<String> = array_items(runtime::send(set, "allObjects", &[]))
        .into_iter()
        .map(string::get)
        .collect();
    assert_eq!(ordered, ["d", "b", "e", "c", "a"], "sets come out the same way");
    assert_eq!(
        string::get(runtime::send(set, "anyObject", &[])),
        "d",
        "anyObject is the first bucket"
    );
}

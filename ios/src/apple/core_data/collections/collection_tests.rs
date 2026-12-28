//! Unit tests for `NSArray` and `NSDictionary` ownership, subclasses, sorting, and exceptions.
//!
//! Used by `cargo test` via `super::collection_tests`. Covers dictionary replacement, retain
//! counting on copies and mutations, custom `-isEqual:` string keys, class-cluster subclasses,
//! non-total-order sorting, and Foundation exception behavior.
//!
//! Uses `super` collection helpers, `crate::apple::core_data::{exception, string}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::loader::run::setup`.
//!
//! Main parts, in order: shared mock statics and Objective-C callbacks, ownership and lookup
//! tests, foreign/subclass primitive tests, sorting tests, and copy/exception tests.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Mutex, Once};

use super::dictionary::dictionary_object_for_key;
use super::{
    array_from, array_items, dictionary_from, dictionary_get, dictionary_pairs, enumerator, keys_equal, number_as_i64,
    number_int,
};
use crate::apple::core_data::{exception, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

static PICKY_ASKED: AtomicUsize = AtomicUsize::new(0);
static FOREIGN: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());
static OWN_LIST: Mutex<Vec<Id>> = Mutex::new(Vec::new());
static OWN_WORDS: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());
static ORDER_STEP: AtomicUsize = AtomicUsize::new(1);

extern "C" fn picky_is_equal(_this: Id, _: Sel, _other: Id) -> bool {
    PICKY_ASKED.fetch_add(1, AtomicOrdering::SeqCst);
    true
}

extern "C" fn foreign_count(_this: Id, _: Sel) -> usize {
    FOREIGN.lock().unwrap().len()
}

extern "C" fn foreign_object_for_key(_this: Id, _: Sel, key: Id) -> Id {
    FOREIGN
        .lock()
        .unwrap()
        .iter()
        .find(|(stored_key, _)| keys_equal(*stored_key, key))
        .map_or(0, |(_, value)| *value)
}

extern "C" fn foreign_key_enumerator(_this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = FOREIGN.lock().unwrap().iter().map(|(key, _)| *key).collect();
    runtime::send(array_from(&keys), "objectEnumerator", &[])
}

extern "C" fn foreign_object_at(_this: Id, _: Sel, index: usize) -> Id {
    FOREIGN.lock().unwrap()[index].1
}

extern "C" fn own_count(_this: Id, _: Sel) -> usize {
    OWN_LIST.lock().unwrap().len()
}

extern "C" fn own_object_at(_this: Id, _: Sel, index: usize) -> Id {
    OWN_LIST.lock().unwrap()[index]
}

extern "C" fn own_insert(_this: Id, _: Sel, item: Id, index: usize) {
    OWN_LIST.lock().unwrap().insert(index, item);
}

extern "C" fn own_remove_at(_this: Id, _: Sel, index: usize) {
    OWN_LIST.lock().unwrap().remove(index);
}

extern "C" fn own_replace(_this: Id, _: Sel, index: usize, item: Id) {
    OWN_LIST.lock().unwrap()[index] = item;
}

extern "C" fn own_words_count(_this: Id, _: Sel) -> usize {
    OWN_WORDS.lock().unwrap().len()
}

extern "C" fn own_words_get(_this: Id, _: Sel, key: Id) -> Id {
    let words = OWN_WORDS.lock().unwrap().clone();
    words
        .into_iter()
        .find(|(stored_key, _)| keys_equal(*stored_key, key))
        .map_or(0, |(_, value)| value)
}

extern "C" fn own_words_keys(_this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = OWN_WORDS.lock().unwrap().iter().map(|(key, _)| *key).collect();
    enumerator(keys)
}

extern "C" fn own_words_set(_this: Id, _: Sel, value: Id, key: Id) {
    let mut words = OWN_WORDS.lock().unwrap();
    let text = string::get(key);
    words.retain(|(stored_key, _)| string::get(*stored_key) != text);
    words.push((key, value));
}

extern "C" fn own_words_remove(_this: Id, _: Sel, key: Id) {
    let text = string::get(key);
    OWN_WORDS
        .lock()
        .unwrap()
        .retain(|(stored_key, _)| string::get(*stored_key) != text);
}

extern "C" fn shouting_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    let value = dictionary_object_for_key(this, 0, key);
    if value == 0 {
        0
    } else {
        string::make(&string::get(value).to_uppercase())
    }
}

/// Non-transitive comparator returning pseudo-random orderings to exercise merge-sort resilience.
extern "C" fn fickle_order(_first: Id, _second: Id, _context: usize) -> isize {
    let step = ORDER_STEP
        .fetch_add(1, AtomicOrdering::SeqCst)
        .wrapping_mul(2_654_435_761)
        >> 7;
    (step % 3) as isize - 1
}

/// Returns 32-bit zero-extended `NSOrderedAscending` (`0xFFFFFFFF`) as a 32-bit game does.
extern "C" fn narrow_order(first: Id, second: Id, _context: usize) -> usize {
    match number_as_i64(first).cmp(&number_as_i64(second)) {
        Ordering::Less => 0xFFFF_FFFF,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

fn texts(list: Id) -> Vec<String> {
    array_items(list).into_iter().map(string::get).collect()
}

/// Checks that `-setDictionary:` replaces all entries and nil clears the table.
#[own_test]
fn set_dictionary_replaces_every_entry() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let key = |name: &str| string::make(name);
    let mine = runtime::send(
        dictionary_from(&[(key("old"), number_int(1)), (key("kept"), number_int(2))]),
        "mutableCopy",
        &[],
    );
    let other = dictionary_from(&[(key("kept"), number_int(3)), (key("new"), number_int(4))]);
    runtime::send(mine, "setDictionary:", &[other]);
    assert!(
        runtime::send(mine, "isEqual:", &[other]) & 0xFF != 0,
        "{}",
        string::describe(mine)
    );
    runtime::send(mine, "setDictionary:", &[0]);
    assert_eq!(dictionary_pairs(mine).len(), 0, "nil empties it");
}

/// Checks that `mutableCopy` retains each entry so the copy outlives earlier owners.
#[own_test]
fn mutable_copies_keep_their_entries() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let data = runtime::send(runtime::class_named("NSMutableData"), "alloc", &[]);
    let data = runtime::send(data, "initWithLength:", &[1]);
    assert_eq!(counted::count(data), Some(1), "one reference, the caller's");
    let key = string::make("pixels");
    let list = array_from(&[data]);
    let words = dictionary_from(&[(key, data)]);
    assert_eq!(counted::count(data), Some(3), "the source collections keep it");
    let list_copy = runtime::send(list, "mutableCopy", &[]);
    let words_copy = runtime::send(words, "mutableCopy", &[]);
    assert_eq!(counted::count(data), Some(5), "both copies keep their entry");
    for _ in 0..4 {
        counted::release(data);
    }
    assert_eq!(counted::count(data), Some(1), "the copies' entries are alive");
    assert_eq!(runtime::send(list_copy, "objectAtIndex:", &[0]), data);
    assert_eq!(runtime::send(words_copy, "objectForKey:", &[key]), data);
}

/// Checks fast UTF-16 key comparison for plain strings while invoking custom `-isEqual:` overrides.
#[own_test]
fn string_keys_compare_text_and_custom_is_equal_is_asked() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let key = |name: &str| string::make(name);
    let picky = {
        let mut runtime_state = runtime::lock();
        let string_class = runtime_state.by_name["NSString"];
        let class = runtime_state.define_class("PickyKeyString", string_class, 16);
        let is_equal = runtime_state.sel("isEqual:");
        runtime_state.add_method(class, is_equal, picky_is_equal as usize);
        class
    };
    let odd = runtime::alloc_instance(picky);
    assert!(string::plain_units(key("wand")).is_some());
    assert!(string::plain_units(odd).is_none(), "its own -isEqual: answers");
    let (one, two, three) = (number_int(1), number_int(2), number_int(3));
    let words = dictionary_from(&[(key("hat"), one), (key("wand"), two)]);
    assert_eq!(dictionary_get(words, key("wand")), two, "an equal text, another object");
    assert_eq!(dictionary_get(words, key("staff")), 0);
    let picky_words = dictionary_from(&[(odd, three)]);
    assert_eq!(dictionary_get(picky_words, key("anything")), three);
    assert!(
        PICKY_ASKED.load(AtomicOrdering::SeqCst) > 0,
        "the key's own -isEqual: was asked"
    );
}

/// Checks that copying foreign class-cluster collections reads through their primitive methods.
#[own_test]
fn copies_read_other_collections_through_their_primitive_methods() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    *FOREIGN.lock().unwrap() = vec![
        (make_text("icon"), make_text("Card_Spell_Hex.jpg")),
        (make_text("price"), make_text("gold")),
    ];
    let words_class = define_class("TestForeignWords", "NSDictionary", 16);
    methods(
        words_class,
        &[
            ("count", foreign_count as usize),
            ("objectForKey:", foreign_object_for_key as usize),
            ("keyEnumerator", foreign_key_enumerator as usize),
        ],
    );
    let list_class = define_class("TestForeignList", "NSArray", 16);
    methods(
        list_class,
        &[
            ("count", foreign_count as usize),
            ("objectAtIndex:", foreign_object_at as usize),
        ],
    );
    let (words, list) = (
        runtime::alloc_instance(words_class),
        runtime::alloc_instance(list_class),
    );
    let read = |dictionary: Id, key: &str| string::get(runtime::send(dictionary, "objectForKey:", &[make_text(key)]));

    let copy = runtime::send(
        runtime::class_named("NSMutableDictionary"),
        "dictionaryWithDictionary:",
        &[words],
    );
    assert_eq!(
        (read(copy, "icon").as_str(), read(copy, "price").as_str()),
        ("Card_Spell_Hex.jpg", "gold")
    );
    let merged = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    runtime::send(merged, "addEntriesFromDictionary:", &[words]);
    assert_eq!(read(merged, "icon"), "Card_Spell_Hex.jpg");
    let items = runtime::send(runtime::class_named("NSArray"), "arrayWithArray:", &[list]);
    let found: Vec<String> = array_items(items).into_iter().map(string::get).collect();
    assert_eq!(found, ["Card_Spell_Hex.jpg", "gold"]);
}

/// Checks that `-addObjectsFromArray:` retains every entry added to the destination array.
#[own_test]
fn apple_adding_from_another_array_keeps_each_entry() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let data = runtime::send(
        runtime::send(runtime::class_named("NSMutableData"), "alloc", &[]),
        "initWithLength:",
        &[1],
    );
    let source = array_from(&[data]);
    assert_eq!(counted::count(data), Some(2));
    let list = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
    runtime::send(list, "addObjectsFromArray:", &[source]);
    assert_eq!(counted::count(data), Some(3), "the new array keeps its entry");
}

/// Checks that `-removeObjectIdenticalTo:` removes by object pointer identity only.
#[own_test]
fn apple_remove_identical_removes_only_that_object() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let (first, second) = (string::make("same"), string::make("same"));
    let list = runtime::send(array_from(&[first, second]), "mutableCopy", &[]);
    runtime::send(list, "removeObjectIdenticalTo:", &[first]);
    assert_eq!(array_items(list), [second]);
}

/// Checks that non-primitive array and dictionary methods route through subclass primitives.
#[own_test]
fn apple_collection_methods_go_through_subclass_primitives() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    let list_class = define_class("TestOwnStorageList", "NSMutableArray", 16);
    methods(
        list_class,
        &[
            ("count", own_count as usize),
            ("objectAtIndex:", own_object_at as usize),
            ("insertObject:atIndex:", own_insert as usize),
            ("removeObjectAtIndex:", own_remove_at as usize),
            ("replaceObjectAtIndex:withObject:", own_replace as usize),
        ],
    );
    let list = runtime::alloc_instance(list_class);
    let (first, second, third) = (make_text("a"), make_text("b"), make_text("c"));
    runtime::send(list, "addObject:", &[second]);
    assert_eq!(
        *OWN_LIST.lock().unwrap(),
        [second],
        "addObject: inserts through the primitive"
    );
    assert_eq!(runtime::send(list, "lastObject", &[]), second);
    assert_eq!(runtime::send(list, "firstObject", &[]), second);
    assert_eq!(runtime::send(list, "containsObject:", &[make_text("b")]) & 0xFF, 1);
    assert_eq!(runtime::send(list, "indexOfObject:", &[make_text("b")]), 0);
    runtime::send(list, "addObjectsFromArray:", &[array_from(&[third, first])]);
    runtime::send(list, "sortUsingSelector:", &[runtime::sel("compare:")]);
    assert_eq!(texts(list), ["a", "b", "c"]);
    runtime::send(list, "exchangeObjectAtIndex:withObjectAtIndex:", &[0, 2]);
    assert_eq!(texts(list), ["c", "b", "a"]);
    let mut state = [0usize; 8];
    let mut buffer = [0 as Id; 4];
    let got = runtime::send(
        list,
        "countByEnumeratingWithState:objects:count:",
        &[state.as_mut_ptr() as usize, buffer.as_mut_ptr() as usize, 4],
    );
    assert_eq!(got, 3, "fast enumeration reads the primitives");
    runtime::send(list, "removeObject:", &[make_text("b")]);
    runtime::send(list, "removeLastObject", &[]);
    assert_eq!(texts(list), ["c"]);
    runtime::send(list, "removeAllObjects", &[]);
    assert!(OWN_LIST.lock().unwrap().is_empty());

    let words_class = define_class("TestOwnStorageWords", "NSMutableDictionary", 16);
    methods(
        words_class,
        &[
            ("count", own_words_count as usize),
            ("objectForKey:", own_words_get as usize),
            ("keyEnumerator", own_words_keys as usize),
            ("setObject:forKey:", own_words_set as usize),
            ("removeObjectForKey:", own_words_remove as usize),
        ],
    );
    let words = runtime::alloc_instance(words_class);
    runtime::send(words, "setValue:forKey:", &[make_text("gold"), make_text("price")]);
    runtime::send(
        words,
        "addEntriesFromDictionary:",
        &[dictionary_from(&[(make_text("icon"), make_text("hex.jpg"))])],
    );
    assert_eq!(
        OWN_WORDS.lock().unwrap().len(),
        2,
        "both went through setObject:forKey:"
    );
    assert_eq!(
        string::get(runtime::send(words, "valueForKey:", &[make_text("price")])),
        "gold"
    );
    assert_eq!(texts(runtime::send(words, "allKeys", &[])), ["price", "icon"]);
    assert_eq!(texts(runtime::send(words, "allValues", &[])), ["gold", "hex.jpg"]);
    let mut state = [0usize; 8];
    let got = runtime::send(
        words,
        "countByEnumeratingWithState:objects:count:",
        &[state.as_mut_ptr() as usize, buffer.as_mut_ptr() as usize, 4],
    );
    assert_eq!(got, 2);
    runtime::send(words, "setValue:forKey:", &[0, make_text("price")]);
    assert_eq!(
        OWN_WORDS.lock().unwrap().len(),
        1,
        "nil removes through removeObjectForKey:"
    );
    runtime::send(words, "removeAllObjects", &[]);
    assert!(OWN_WORDS.lock().unwrap().is_empty());
}

/// Checks that overriding only `-objectForKey:` still routes value reads through the override.
#[own_test]
fn apple_subclass_overriding_one_reading_primitive_is_read_through_it() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    let class = define_class("TestShoutingWords", "NSMutableDictionary", 16);
    methods(class, &[("objectForKey:", shouting_object_for_key as usize)]);
    let words = runtime::alloc_instance(class);
    runtime::send(words, "setObject:forKey:", &[make_text("gold"), make_text("price")]);
    assert_eq!(texts(runtime::send(words, "allValues", &[])), ["GOLD"]);
    assert_eq!(
        string::get(runtime::send(words, "valueForKey:", &[make_text("price")])),
        "GOLD"
    );
    assert_eq!(texts(runtime::send(words, "allKeys", &[])), ["price"]);
}

/// Checks merge sort with a non-total-order comparator and 32-bit `NSComparisonResult` values.
#[own_test]
fn apple_sorting_takes_any_comparator() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let list = runtime::send(
        array_from(&(0..60).map(number_int).collect::<Vec<_>>()),
        "mutableCopy",
        &[],
    );
    for _ in 0..20 {
        runtime::send(list, "sortUsingFunction:context:", &[fickle_order as usize, 0]);
    }
    assert_eq!(array_items(list).len(), 60);
    let sorted = runtime::send(
        array_from(&[number_int(3), number_int(1), number_int(2)]),
        "sortedArrayUsingFunction:context:",
        &[narrow_order as usize, 0],
    );
    assert_eq!(
        array_items(sorted).into_iter().map(number_as_i64).collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

/// Checks immutable `-copy`, catchable out-of-bounds/nil exceptions, and dictionary key copying.
#[own_test]
fn apple_collections_copy_raise_and_copy_keys_as_foundation_does() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    let list = array_from(&[make_text("a")]);
    assert_eq!(runtime::send(list, "copy", &[]), list);
    let words = dictionary_from(&[(make_text("k"), make_text("v"))]);
    assert_eq!(runtime::send(words, "copy", &[]), words);
    assert_ne!(runtime::send(list, "mutableCopy", &[]), list);
    let set = runtime::send(runtime::class_named("NSSet"), "setWithObject:", &[make_text("a")]);
    assert_eq!(runtime::send(set, "copy", &[]), set);

    let name_of = |raised: Option<Id>| raised.map(|item| string::get(runtime::send(item, "name", &[])));
    let mutable = runtime::send(list, "mutableCopy", &[]);
    let (_, raised) = exception::catching(|| runtime::send(mutable, "insertObject:atIndex:", &[make_text("b"), 5]));
    assert_eq!(name_of(raised).as_deref(), Some("NSRangeException"));
    assert_eq!(array_items(mutable).len(), 1, "nothing inserted");
    let (_, raised) = exception::catching(|| runtime::send(mutable, "addObject:", &[0]));
    assert_eq!(name_of(raised).as_deref(), Some("NSInvalidArgumentException"));
    let (got, raised) = exception::catching(|| runtime::send(mutable, "objectAtIndex:", &[5]));
    assert_eq!((got, name_of(raised).as_deref()), (0, Some("NSRangeException")));
    let table = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    let (_, raised) = exception::catching(|| runtime::send(table, "setObject:forKey:", &[0, make_text("k")]));
    assert_eq!(name_of(raised).as_deref(), Some("NSInvalidArgumentException"));
    assert_eq!(dictionary_pairs(table).len(), 0);

    // A mutable key is copied, so mutating it later leaves the stored key unchanged.
    let key = runtime::send(array_from(&[make_text("x")]), "mutableCopy", &[]);
    runtime::send(table, "setObject:forKey:", &[make_text("v"), key]);
    assert_ne!(dictionary_pairs(table)[0].0, key);
}

//! Unit tests and shared test fixtures for `NSObject`, Key-Value Coding, ivar fields, and allocation.
//!
//! Used by `super` under `#[cfg(feature = "own_tests")]` and shared with `super::observing_tests` (via `make_thing`,
//! `note_taker`, `setup_once`, `text`, `thing_title`, and `thing_child`). Uses `super::fields`,
//! `crate::apple::shared::{counted, properties}`, `crate::apple_objects::runtime`, `crate::loader`,
//! and `crate::fw::{collections, exception, string}`.
//!
//! Main parts, in order: imports and constants, shared KVC/KVO test fixtures, KVC key-path and
//! exception tests, `+allocWithZone:` and ivar KVC tests, and game-object dealloc and field layout tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Duration;

use crate::apple::core_data::collections;
use crate::apple::core_data::exception;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::{report, run, symbols};

use super::fields::{read_field, write_field, FieldsHook, EXTRA_FIELDS};
use super::{class_methods, define_class, methods, set_extra_method_types, Field};

const INSTANCE_HEADER_BYTES: usize = 8;
const IVAR_INSTANCE_BYTES: usize = 16;
const IVAR_FIELD_OFFSET: usize = 8;
const OPTION_NEW: usize = 1;
const FIELD_WORD_BYTES: usize = 4;

/// Recorded KVO notification: observer, key path, optional `new`/`old` strings, and Prior flag.
type Note = (Id, String, Option<String>, Option<String>, bool);

static NOTES: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static SINGLETON: AtomicUsize = AtomicUsize::new(0);
/// Previous fields hook saved while the ivar KVC test temporarily installs its own.
static EARLIER_FIELDS: Mutex<Option<FieldsHook>> = Mutex::new(None);

/// Runs `crate::loader::run::setup` once per test process before Objective-C tests execute.
pub(super) fn setup_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

pub(super) extern "C" fn thing_title(this: Id, _: Sel) -> Id {
    property_get(this, "title").unwrap_or(0) as Id
}

pub(super) extern "C" fn thing_child(this: Id, _: Sel) -> Id {
    property_get(this, "child").unwrap_or(0) as Id
}

/// Allocates a `KvcTestThing` instance with `title`, `count`, and `child` properties initialized.
pub(super) fn make_thing(title: &str, count: i64, child: Id) -> Id {
    static CLASS: OnceLock<Class> = OnceLock::new();
    let class = *CLASS.get_or_init(|| {
        let class = define_class("KvcTestThing", "NSObject", INSTANCE_HEADER_BYTES);
        methods(
            class,
            &[
                ("title", thing_title as usize),
                ("setTitle:", thing_set_title as usize),
                ("count", thing_count as usize),
                ("setCount:", thing_set_count as usize),
                ("ratio", thing_ratio as usize),
                ("setRatio:", thing_set_ratio as usize),
                ("child", thing_child as usize),
                ("setChild:", thing_set_child as usize),
                ("nothing", thing_nothing as usize),
                ("label", thing_label as usize),
                ("getLabel", thing_get_label as usize),
            ],
        );
        set_extra_method_types(test_types);
        class
    });
    let object = runtime::alloc_instance(class);
    property_set(object, "title", string::make(title) as u64);
    property_set(object, "count", count as u64);
    property_set(object, "child", child as u64);
    object
}

/// Returns a fresh KVO observer instance and a closure draining the notifications it received.
pub(super) fn note_taker() -> (Id, impl Fn() -> Vec<(String, Option<String>, Option<String>, bool)>) {
    static CLASS: OnceLock<Class> = OnceLock::new();
    let class = *CLASS.get_or_init(|| {
        let class = define_class("KvoNoteWatcher", "NSObject", INSTANCE_HEADER_BYTES);
        methods(
            class,
            &[("observeValueForKeyPath:ofObject:change:context:", note_observe as usize)],
        );
        class
    });
    let watcher = runtime::alloc_instance(class);
    let take = move || {
        let mut all = NOTES.lock().unwrap();
        let (mine, others): (Vec<Note>, Vec<Note>) = all.drain(..).partition(|note| note.0 == watcher);
        *all = others;
        mine.into_iter()
            .map(|(_, path, new_value, old_value, prior)| (path, new_value, old_value, prior))
            .collect()
    };
    (watcher, take)
}

pub(super) fn text(value: &str) -> Option<String> {
    Some(value.to_string())
}

extern "C" fn thing_set_title(this: Id, _: Sel, title: Id) {
    property_set(this, "title", title as u64);
}

extern "C" fn thing_count(this: Id, _: Sel) -> i64 {
    property_get(this, "count").unwrap_or(0) as i64
}

extern "C" fn thing_set_count(this: Id, _: Sel, count: i64) {
    property_set(this, "count", count as u64);
}

extern "C" fn thing_ratio(this: Id, _: Sel) -> f64 {
    property_get(this, "ratio").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn thing_set_ratio(this: Id, _: Sel, ratio: f64) {
    property_set(this, "ratio", ratio.to_bits());
}

extern "C" fn thing_set_child(this: Id, _: Sel, child: Id) {
    property_set(this, "child", child as u64);
}

extern "C" fn thing_nothing(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn thing_label(_this: Id, _: Sel) -> Id {
    string::make("plain")
}

extern "C" fn thing_get_label(_this: Id, _: Sel) -> Id {
    string::make("get")
}

/// Supplies Objective-C method type encodings for `KvcTestThing`, matching how the 32-bit bridge does.
fn test_types(class: Class, selector: Sel) -> Option<String> {
    let (class_name, name) = {
        let state = lock();
        (state.class_name(class), state.sel_name(selector))
    };
    if class_name != "KvcTestThing" {
        return None;
    }
    Some(
        match name.as_str() {
            "count" => "q@:",
            "setCount:" => "v@:q",
            "ratio" => "d@:",
            "setRatio:" => "v@:d",
            _ => "@@:",
        }
        .to_string(),
    )
}

extern "C" fn note_observe(this: Id, _: Sel, path: Id, _object: Id, change: Id, _context: usize) {
    let entry = |key: &str| {
        let value = collections::dictionary_get(change, string::make(key));
        (value != 0).then(|| {
            if string::is_string(value) {
                string::get(value)
            } else {
                string::describe(value)
            }
        })
    };
    let prior = collections::dictionary_get(change, string::make("notificationIsPrior")) != 0;
    NOTES
        .lock()
        .unwrap()
        .push((this, string::get(path), entry("new"), entry("old"), prior));
}

extern "C" fn singleton_alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(class);
    SINGLETON.store(object, Ordering::SeqCst);
    object
}

/// Exposes `_title` at offset 8 on ivar test classes and delegates all other objects to `EARLIER_FIELDS`.
fn ivar_fields(object: Id, name: &str) -> Option<Field> {
    let class_name = {
        let state = lock();
        state.class_name(state.class_of(object))
    };
    if matches!(class_name.as_str(), "KvcIvarThing" | "KvcClosedThing") {
        return (name == "_title").then(|| Field {
            at: object + IVAR_FIELD_OFFSET,
            kind: "@".into(),
            guest: false,
        });
    }
    let earlier = *EARLIER_FIELDS.lock().unwrap();
    earlier.and_then(|hook| hook(object, name))
}

extern "C" fn closed_ivars(_class: Class, _: Sel) -> bool {
    false
}

/// Key-value coding boxes getter scalars, traverses object/dictionary key paths, unboxes setters,
/// and evaluates collection operators (`@sum`, `@max`, `@min`, `@avg`, `@count`).
#[own_test]
fn key_paths_reach_through_objects_and_collections() {
    setup_once();
    let make_string = string::make;
    let inner = make_thing("inner", 2, 0);
    let outer = make_thing("outer", 12, inner);
    property_set(outer, "ratio", 0.5f64.to_bits());
    assert_eq!(
        string::get(runtime::send(outer, "valueForKey:", &[make_string("title")])),
        "outer"
    );
    let count = runtime::send(outer, "valueForKey:", &[make_string("count")]);
    assert!(
        collections::is_number(count) && collections::number_as_i64(count) == 12,
        "count boxed as a number"
    );
    assert_eq!(
        collections::number_as_f64(runtime::send(outer, "valueForKey:", &[make_string("ratio")])),
        0.5
    );
    assert_eq!(
        string::get(runtime::send(outer, "valueForKeyPath:", &[make_string("child.title")])),
        "inner"
    );
    runtime::send(
        outer,
        "setValue:forKey:",
        &[collections::number_int(-3), make_string("count")],
    );
    assert_eq!(thing_count(outer, 0), -3);
    runtime::send(
        outer,
        "setValue:forKey:",
        &[collections::number_float(0.25), make_string("ratio")],
    );
    assert_eq!(thing_ratio(outer, 0), 0.25);
    runtime::send(
        outer,
        "setValue:forKeyPath:",
        &[make_string("renamed"), make_string("child.title")],
    );
    assert_eq!(string::get(thing_title(inner, 0)), "renamed");
    let values = runtime::send(
        outer,
        "dictionaryWithValuesForKeys:",
        &[collections::array_from(&[make_string("title"), make_string("nothing")])],
    );
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    assert_eq!(
        collections::dictionary_get(values, make_string("nothing")),
        null,
        "nil comes back as NSNull"
    );

    let list = collections::array_from(&[make_thing("a", 1, 0), make_thing("b", 5, 0), make_thing("c", 3, 0)]);
    let number = |path: &str| collections::number_as_f64(runtime::send(list, "valueForKeyPath:", &[make_string(path)]));
    assert_eq!(number("@sum.count"), 9.0);
    assert_eq!(number("@max.count"), 5.0);
    assert_eq!(number("@min.count"), 1.0);
    assert_eq!(number("@avg.count"), 3.0);
    assert_eq!(number("@count"), 3.0);
    let titles: Vec<String> = collections::array_items(runtime::send(list, "valueForKey:", &[make_string("title")]))
        .into_iter()
        .map(string::get)
        .collect();
    assert_eq!(titles, ["a", "b", "c"]);
    let nested = collections::dictionary_from(&[(
        make_string("a"),
        collections::dictionary_from(&[(make_string("b"), make_string("deep"))]),
    )]);
    assert_eq!(
        string::get(runtime::send(nested, "valueForKeyPath:", &[make_string("a.b")])),
        "deep"
    );
}

/// Checks Apple's KVC getter search order (`get<Key>` first), `@count` ignoring trailing paths,
/// and `NSUnknownKeyException` interrupting array-wide `setValue:forKey:`.
#[own_test]
fn key_value_coding_follows_apples_rules() {
    setup_once();
    let make_string = string::make;
    let one = make_thing("one", 1, 0);
    assert_eq!(
        string::get(runtime::send(one, "valueForKey:", &[make_string("label")])),
        "get"
    );
    let list = collections::array_from(&[make_thing("a", 1, 0), make_thing("b", 2, 0)]);
    assert_eq!(
        collections::number_as_i64(runtime::send(list, "valueForKeyPath:", &[make_string("@count.child")])),
        2
    );
    for (raised, action) in [
        (
            exception::catching(|| runtime::send(one, "valueForKey:", &[make_string("nope")])).1,
            "get",
        ),
        (
            exception::catching(|| runtime::send(one, "setValue:forKey:", &[make_string("x"), make_string("nope")])).1,
            "set",
        ),
    ] {
        let raised = raised.unwrap_or_else(|| panic!("{action} of an unknown key raised nothing"));
        // On Apple, the constant `NSUndefinedKeyException` holds `@"NSUnknownKeyException"`.
        let (constant, _) = symbols::lookup("NSUndefinedKeyException").expect("NSUndefinedKeyException exported");
        let constant = string::get(unsafe { *(constant as *const Id) });
        assert_eq!(constant, "NSUnknownKeyException");
        assert_eq!(string::get(runtime::send(raised, "name", &[])), constant);
        assert!(string::get(runtime::send(raised, "reason", &[]))
            .contains("not key value coding-compliant for the key nope"));
    }
    // A raised exception stops the host method so later array elements are untouched.
    let plain = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    let after = make_thing("after", 1, 0);
    let mixed = collections::array_from(&[plain, after]);
    let (_, raised) = exception::catching(|| {
        runtime::send(
            mixed,
            "setValue:forKey:",
            &[make_string("changed"), make_string("title")],
        )
    });
    assert!(raised.is_some(), "the plain object has no title");
    assert_eq!(string::get(thing_title(after, 0)), "after");
}

/// Apple's `+alloc` delegates to a class's custom `+allocWithZone:` (used by singleton stores).
#[own_test]
fn alloc_goes_through_class_alloc_with_zone() {
    setup_once();
    let class = define_class("AllocZoneSingleton", "NSObject", INSTANCE_HEADER_BYTES);
    class_methods(class, &[("allocWithZone:", singleton_alloc_with_zone as usize)]);
    let object = runtime::send(class, "alloc", &[]);
    assert_ne!(object, 0);
    assert_eq!(SINGLETON.load(Ordering::SeqCst), object);
    let made = runtime::send(class, "new", &[]);
    assert_eq!(SINGLETON.load(Ordering::SeqCst), made);
}

/// KVC ivar fallback notifies observers on writes and respects `+accessInstanceVariablesDirectly`.
#[own_test]
fn key_value_coding_of_an_ivar_notifies_and_asks_the_class_first() {
    setup_once();
    let make_string = string::make;
    // The fields hook is process-wide: delegate unknown objects and restore on drop.
    let earlier = (*EXTRA_FIELDS.write().unwrap()).replace(ivar_fields);
    *EARLIER_FIELDS.lock().unwrap() = earlier;
    struct Restore(Option<FieldsHook>);
    impl Drop for Restore {
        fn drop(&mut self) {
            *EXTRA_FIELDS.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = self.0;
        }
    }
    let _restore = Restore(earlier);
    let open = define_class("KvcIvarThing", "NSObject", IVAR_INSTANCE_BYTES);
    let closed = define_class("KvcClosedThing", "NSObject", IVAR_INSTANCE_BYTES);
    class_methods(closed, &[("accessInstanceVariablesDirectly", closed_ivars as usize)]);
    let (watcher, take) = note_taker();
    let object = runtime::alloc_instance(open);
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW, 0],
    );
    runtime::send(
        object,
        "setValue:forKey:",
        &[make_string("first"), make_string("title")],
    );
    assert_eq!(
        take(),
        [("title".to_string(), text("first"), None, false)],
        "an ivar set by setValue:forKey:"
    );
    assert_eq!(
        string::get(runtime::send(object, "valueForKey:", &[make_string("title")])),
        "first"
    );
    let shut = runtime::alloc_instance(closed);
    let (_, raised) = exception::catching(|| runtime::send(shut, "valueForKey:", &[make_string("title")]));
    assert!(raised.is_some(), "no ivar access: an unknown key");
}

/// Removing an unregistered observer raises `NSRangeException` and nil for a number raises `NSInvalidArgumentException`.
#[own_test]
fn removing_unregistered_observer_and_setting_nil_number_raise() {
    setup_once();
    let make_string = string::make;
    let (watcher, _take) = note_taker();
    let object = make_thing("target", 3, 0);
    let name_of = |raised: Option<Id>| raised.map(|thrown| string::get(runtime::send(thrown, "name", &[])));
    let (_, raised) =
        exception::catching(|| runtime::send(object, "removeObserver:forKeyPath:", &[watcher, make_string("title")]));
    assert_eq!(name_of(raised), text("NSRangeException"), "not registered");
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW, 0],
    );
    let (_, raised) =
        exception::catching(|| runtime::send(object, "removeObserver:forKeyPath:", &[watcher, make_string("title")]));
    assert_eq!(raised, None, "registered");
    let (_, raised) = exception::catching(|| runtime::send(object, "setValue:forKey:", &[0, make_string("count")]));
    assert_eq!(name_of(raised), text("NSInvalidArgumentException"), "nil for a number");
    assert_eq!(thing_count(object, 0), 3);
}

/// A 32-bit game object's `-retain`/`-release`/`-autorelease` count it and log dealloc at safe points.
#[own_test]
fn game_object_last_release_is_logged_as_would_be_dealloc() {
    setup_once();
    let class = define_class("GameCountedThing", "NSObject", INSTANCE_HEADER_BYTES);
    counted::count_game_class(class);
    let object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::watch_game_object(object);
    runtime::send(object, "retain", &[]);
    assert_eq!(counted::game_count(object), Some(2));
    runtime::send(object, "release", &[]);
    let mut watch = report::LineWatch::now();
    runtime::send(object, "release", &[]);
    assert_eq!(counted::game_count(object), Some(0));
    counted::dealloc_pending();
    assert!(
        watch.wait_for(
            &format!("dealloc GameCountedThing {object:#x}"),
            // Written by this thread, during the call above.
            Duration::ZERO,
        ),
        "logged"
    );
    let pooled = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::watch_game_object(pooled);
    let mark = counted::pool_mark();
    runtime::send(pooled, "autorelease", &[]);
    assert_eq!(
        counted::game_count(pooled),
        Some(1),
        "an autorelease waits for its pool"
    );
    counted::pool_drain(mark);
    assert_eq!(counted::game_count(pooled), Some(0));
}

/// 32-bit guest fields treat `long` as 4 bytes, allow 4-byte-aligned doubles, and leave neighbors intact.
#[own_test]
fn fields_read_and_write_in_their_classes_layout() {
    setup_once();
    let mut words = [0u32, 0xAAAA_AAAA, 0, 0, 0xBBBB_BBBB];
    let address_of = |i: usize, words: &mut [u32; 5]| words.as_mut_ptr() as usize + FIELD_WORD_BYTES * i;
    let long_field = Field {
        at: address_of(0, &mut words),
        kind: "l".into(),
        guest: true,
    };
    assert!(write_field(&long_field, collections::number_int(-7)));
    assert_eq!(words[..2], [(-7i32) as u32, 0xAAAA_AAAA]);
    assert_eq!(collections::number_as_i64(read_field(&long_field).unwrap()), -7);
    let double_field = Field {
        at: address_of(2, &mut words),
        kind: "d".into(),
        guest: true,
    };
    assert!(write_field(&double_field, collections::number_float(2.5)));
    assert_eq!(collections::number_as_f64(read_field(&double_field).unwrap()), 2.5);
    assert_eq!(words[4], 0xBBBB_BBBB);
}

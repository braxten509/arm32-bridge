//! CloudKit, kept on this phone only: containers, databases, records, operations and the sync engine.
//!
//! With iCloud on this phone (`shared::cloud_switch`) every call works on files in the app's own folder
//! and ends soon. Without it every call says that nobody is signed in, as on an iPhone. Nothing is ever
//! sent anywhere, and there is never another device.
//!
//! Used by `super::newer::register`. Uses `shared::{cloud_switch, described, object, properties}`,
//! `core_data` for values and predicates, and `services::extras` for dates and errors.
//!
//! Main parts, in order: the modules, `register`, and the helpers they all use: making objects,
//! holding values in them and calling a game's block.

mod account;
mod convenience;
mod database;
mod errors;
mod fields;
mod names;
mod operations;
mod query;
mod record;
mod requests;
mod shared_classes;
mod store;
mod subscriptions;
mod sync_engine;
mod sync_parts;
mod sync_pending;
mod sync_state;
mod zone_operations;

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const DEFAULT_ZONE: &str = "_defaultZone";
const CURRENT_USER: &str = "__defaultOwner__";
/// The most items one request may carry, and the most records one page of answers holds.
const MOST_ITEMS: usize = 400;
/// The most letters a name of a record, zone, type or value may have.
const MOST_LETTERS: usize = 255;

/// Makes every class. Sharing's `CKShare`, made later, builds on `CKRecord` from here.
pub(super) fn register() {
    names::register();
    record::register();
    shared_classes::register();
    query::register();
    subscriptions::register();
    account::register();
    convenience::register();
    operations::register();
    sync_parts::register();
    sync_engine::register();
}

/// Objects of this class are freed once nothing uses them; all they hold are properties.
fn swept(class: Class) {
    sweeper::sweep_releasing_class(class, |_| {});
}

/// A new object after `alloc` and `init`, which the pool frees.
fn made(class: &str) -> Id {
    let new = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(new, "init", &[]))
}

/// A new object without `init`, which the pool frees: for classes a game must not make itself.
fn blank(class: &str) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(class)))
}

fn text(words: &str) -> Id {
    string::hand_out(words)
}

/// The text of a string object; empty for nil.
fn string_of(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

fn held(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn hold(this: Id, key: &'static str, value: Id) {
    property_set_object(this, key, value);
}

fn hold_copy(this: Id, key: &'static str, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, key, copy);
    counted::release(copy);
}

fn date(seconds: f64) -> Id {
    counted::autorelease(extras::date(seconds))
}

/// Seconds since the start of 2001, where Apple's dates begin.
fn now() -> f64 {
    extras::now_since_2001()
}

fn list(items: &[Id]) -> Id {
    counted::autorelease(collections::array_from(items))
}

fn items(array: Id) -> Vec<Id> {
    if array == 0 {
        Vec::new()
    } else {
        collections::array_items(array)
    }
}

fn dictionary(pairs: &[(Id, Id)]) -> Id {
    counted::autorelease(collections::dictionary_from(pairs))
}

fn is_kind(object: Id, class: &str) -> bool {
    runtime::is_kind_of(object, runtime::class_named(class))
}

/// Raises the exception an iPhone raises for a wrong argument.
fn refuse(reason: String) {
    collections::raise_named("NSInvalidArgumentException", reason);
}

/// Raises CloudKit's own exception, for a name or an argument it can't take.
fn complain(reason: String) {
    collections::raise_named("CKException", reason);
}

/// Whether a name is one an iPhone takes: given, and not too long. Raises when it is not.
fn named(what: &str, name: Id) -> bool {
    let words = string_of(name);
    let wrong = if name == 0 {
        format!("{what} can not be nil")
    } else if words.is_empty() {
        format!("{what} can not be empty")
    } else if words.chars().count() > MOST_LETTERS {
        format!("{what} ({words}) is too long")
    } else {
        return true;
    };
    complain(wrong);
    false
}

/// Whether a type or key is made of an English letter or `_`, then letters, numbers and `_`.
fn plain_name(words: &str) -> bool {
    let mut letters = words.chars();
    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && letters.all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
}

/// Calls a game's block with up to five values, here and now.
fn call(block: usize, values: &[usize]) {
    if block == 0 {
        return;
    }
    let mut given = [0usize; 5];
    for (place, &value) in given.iter_mut().zip(values) {
        *place = value;
    }
    // SAFETY: a block's function takes the block and then what it was declared with; more is ignored.
    let invoke: extern "C" fn(usize, usize, usize, usize, usize, usize) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let [first, second, third, fourth, fifth] = given;
    invoke(block, first, second, third, fourth, fifth);
}

/// What a block kept as a property of an object is called with.
fn tell(this: Id, block: &str, values: &[usize]) {
    let block = runtime::send(this, block, &[]);
    call(block, values);
}

/// Calls a game's block with these values on another thread; the `objects` among them live until then.
fn later(block: usize, values: [usize; 3], objects: &[Id]) {
    let objects: Vec<Id> = objects.iter().copied().filter(|&object| object != 0).collect();
    objects.iter().for_each(|&object| counted::keep(object));
    done_blocks::tell_words(block, values, objects);
}

/// The method every object answers with itself, for values that can't change.
extern "C" fn same_object(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

/// `<Name: address; rest>`, the shape of CloudKit's descriptions.
fn described_as(this: Id, class: &str, rest: &str) -> Id {
    text(&format!("<{class}: {this:#x}; {rest}>"))
}

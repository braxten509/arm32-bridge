//! Lists that change an object's property when they are changed (`mutableArrayValueForKey:` and its kin).
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `shared::{object, properties, counted}`
//! and `apple_objects::runtime`.
//!
//! Such a list holds nothing itself: it reads the property anew each time, and a change goes through the owner's
//! `insertObject:in…AtIndex:` and the like if it has them, otherwise a changed copy is set, so observers hear of it.
//!
//! Main parts, in order: `register`, finding owner and key, the array's methods, the set's,
//! and the ordered set's.

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{capitalized, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const ARRAY: &str = "NSKeyValueMutableArray";
const SET: &str = "NSKeyValueMutableSet";
const ORDERED: &str = "NSKeyValueMutableOrderedSet";
const SIZE: usize = 24;
/// What an ordered set answers from the property as it is now.
const READING: [&str; 21] = [
    "count",
    "objectAtIndex:",
    "objectAtIndexedSubscript:",
    "firstObject",
    "lastObject",
    "indexOfObject:",
    "containsObject:",
    "array",
    "set",
    "objectEnumerator",
    "reverseObjectEnumerator",
    "enumerateObjectsUsingBlock:",
    "enumerateObjectsWithOptions:usingBlock:",
    "isEqualToOrderedSet:",
    "isEqual:",
    "hash",
    "copyWithZone:",
    "mutableCopyWithZone:",
    "countByEnumeratingWithState:objects:count:",
    "description",
    "valueForKey:",
];
/// What changes it as a whole.
const CHANGING: [&str; 15] = [
    "addObject:",
    "addObjectsFromArray:",
    "removeObject:",
    "removeAllObjects",
    "exchangeObjectAtIndex:withObjectAtIndex:",
    "setObject:atIndex:",
    "setObject:atIndexedSubscript:",
    "unionOrderedSet:",
    "minusOrderedSet:",
    "intersectOrderedSet:",
    "unionSet:",
    "minusSet:",
    "intersectSet:",
    "sortUsingComparator:",
    "removeObjectsInArray:",
];

pub(super) fn register() {
    methods(
        runtime::class_named("NSObject"),
        &[
            ("mutableArrayValueForKey:", array_for as usize),
            ("mutableArrayValueForKeyPath:", array_for_path as usize),
            ("mutableSetValueForKey:", set_for as usize),
            ("mutableSetValueForKeyPath:", set_for_path as usize),
            ("mutableOrderedSetValueForKey:", ordered_for as usize),
            ("mutableOrderedSetValueForKeyPath:", ordered_for_path as usize),
        ],
    );
    let ordered = define_class(ORDERED, "NSMutableOrderedSet", SIZE);
    methods(ordered, &READING.map(|name| (name, ask_current as usize)));
    methods(ordered, &CHANGING.map(|name| (name, change_ordered as usize)));
    methods(
        ordered,
        &[
            ("insertObject:atIndex:", insert_ordered as usize),
            ("removeObjectAtIndex:", remove_ordered as usize),
            ("replaceObjectAtIndex:withObject:", replace_ordered as usize),
        ],
    );
    let array = define_class(ARRAY, "NSMutableArray", SIZE);
    methods(
        array,
        &[
            ("count", count as usize),
            ("objectAtIndex:", object_at as usize),
            ("insertObject:atIndex:", insert as usize),
            ("removeObjectAtIndex:", remove_at as usize),
            ("replaceObjectAtIndex:withObject:", replace_at as usize),
            ("addObject:", add as usize),
            ("removeLastObject", remove_last as usize),
        ],
    );
    let set = define_class(SET, "NSMutableSet", SIZE);
    methods(
        set,
        &[
            ("count", count as usize),
            ("member:", member as usize),
            ("objectEnumerator", enumerator as usize),
            ("addObject:", add_member as usize),
            ("removeObject:", remove_member as usize),
        ],
    );
}

fn made(class: &str, owner: Id, key: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    property_set_object(object, "keyValueOwner", owner);
    property_set_object(object, "keyValueKey", key);
    counted::autorelease(object)
}

/// The object that has the last part of a path, and that part.
fn end_of(this: Id, path: Id) -> (Id, Id) {
    let text = string::get(path);
    match text.rsplit_once('.') {
        None => (this, path),
        Some((before, last)) => {
            let before = counted::autorelease(string::make(before));
            let last = counted::autorelease(string::make(last));
            (runtime::send(this, "valueForKeyPath:", &[before]), last)
        }
    }
}

extern "C" fn array_for(this: Id, _: Sel, key: Id) -> Id {
    made(ARRAY, this, key)
}

extern "C" fn array_for_path(this: Id, _: Sel, path: Id) -> Id {
    let (owner, key) = end_of(this, path);
    made(ARRAY, owner, key)
}

extern "C" fn set_for(this: Id, _: Sel, key: Id) -> Id {
    made(SET, this, key)
}

extern "C" fn set_for_path(this: Id, _: Sel, path: Id) -> Id {
    let (owner, key) = end_of(this, path);
    made(SET, owner, key)
}

extern "C" fn ordered_for(this: Id, _: Sel, key: Id) -> Id {
    made(ORDERED, this, key)
}

extern "C" fn ordered_for_path(this: Id, _: Sel, path: Id) -> Id {
    let (owner, key) = end_of(this, path);
    made(ORDERED, owner, key)
}

fn owner(this: Id) -> Id {
    property_get(this, "keyValueOwner").unwrap_or(0) as Id
}

fn key(this: Id) -> Id {
    property_get(this, "keyValueKey").unwrap_or(0) as Id
}

fn current(this: Id) -> Id {
    match owner(this) {
        0 => 0,
        owner => runtime::send(owner, "valueForKey:", &[key(this)]),
    }
}

extern "C" fn count(this: Id, _: Sel) -> usize {
    match current(this) {
        0 => 0,
        list => runtime::send(list, "count", &[]),
    }
}

/// Sends the owner's own method for a change (`{}` is the key with a capital letter), if it has one.
fn told(this: Id, message: &str, arguments: &[usize]) -> bool {
    let message = message.replace("{}", &capitalized(&string::get(key(this))));
    let has = runtime::responds(owner(this), &message);
    if has {
        runtime::send(owner(this), &message, arguments);
    }
    has
}

/// Sets a changed copy of the property.
fn change(this: Id, empty: &str, message: &str, arguments: &[usize]) {
    let list = current(this);
    let copy = match list {
        0 => runtime::send(runtime::send(runtime::class_named(empty), "alloc", &[]), "init", &[]),
        list => runtime::send(list, "mutableCopy", &[]),
    };
    runtime::send(copy, message, arguments);
    runtime::send(owner(this), "setValue:forKey:", &[copy, key(this)]);
    counted::release(copy);
}

// ----- The array -----

extern "C" fn object_at(this: Id, _: Sel, index: usize) -> Id {
    match current(this) {
        0 => 0,
        list => runtime::send(list, "objectAtIndex:", &[index]),
    }
}

extern "C" fn insert(this: Id, _: Sel, object: Id, index: usize) {
    if !told(this, "insertObject:in{}AtIndex:", &[object, index]) {
        change(this, "NSMutableArray", "insertObject:atIndex:", &[object, index]);
    }
}

extern "C" fn remove_at(this: Id, _: Sel, index: usize) {
    if !told(this, "removeObjectFrom{}AtIndex:", &[index]) {
        change(this, "NSMutableArray", "removeObjectAtIndex:", &[index]);
    }
}

extern "C" fn replace_at(this: Id, _: Sel, index: usize, object: Id) {
    if !told(this, "replaceObjectIn{}AtIndex:withObject:", &[index, object]) {
        change(
            this,
            "NSMutableArray",
            "replaceObjectAtIndex:withObject:",
            &[index, object],
        );
    }
}

extern "C" fn add(this: Id, selector: Sel, object: Id) {
    insert(this, selector, object, count(this, selector));
}

extern "C" fn remove_last(this: Id, selector: Sel) {
    let count = count(this, selector);
    if count > 0 {
        remove_at(this, selector, count - 1);
    }
}

// ----- The set -----

extern "C" fn member(this: Id, _: Sel, object: Id) -> Id {
    match current(this) {
        0 => 0,
        set => runtime::send(set, "member:", &[object]),
    }
}

extern "C" fn enumerator(this: Id, _: Sel) -> Id {
    let set = match current(this) {
        0 => counted::autorelease(extras::set_from(&[])),
        set => set,
    };
    let all = runtime::send(set, "allObjects", &[]);
    let all = if all == 0 {
        counted::autorelease(collections::array_from(&[]))
    } else {
        all
    };
    runtime::send(all, "objectEnumerator", &[])
}

extern "C" fn add_member(this: Id, _: Sel, object: Id) {
    if !told(this, "add{}Object:", &[object]) {
        change(this, "NSMutableSet", "addObject:", &[object]);
    }
}

extern "C" fn remove_member(this: Id, _: Sel, object: Id) {
    if !told(this, "remove{}Object:", &[object]) {
        change(this, "NSMutableSet", "removeObject:", &[object]);
    }
}

// ----- The ordered set -----

/// Passes a question on to the property's value. All of them take and give whole numbers and objects only.
extern "C" fn ask_current(this: Id, selector: Sel, first: usize, second: usize, third: usize) -> usize {
    let list = match current(this) {
        0 => runtime::send(runtime::class_named("NSOrderedSet"), "orderedSet", &[]),
        list => list,
    };
    let message = runtime::lock().sel_name(selector);
    runtime::send(list, &message, &[first, second, third])
}

extern "C" fn change_ordered(this: Id, selector: Sel, first: usize, second: usize) {
    let message = runtime::lock().sel_name(selector);
    change(this, "NSMutableOrderedSet", &message, &[first, second]);
}

extern "C" fn insert_ordered(this: Id, selector: Sel, object: Id, index: usize) {
    let is_there = runtime::send(this, "containsObject:", &[object]) & 0xFF != 0;
    if !is_there && !told(this, "insertObject:in{}AtIndex:", &[object, index]) {
        change_ordered(this, selector, object, index);
    }
}

extern "C" fn remove_ordered(this: Id, selector: Sel, index: usize) {
    if !told(this, "removeObjectFrom{}AtIndex:", &[index]) {
        change_ordered(this, selector, index, 0);
    }
}

extern "C" fn replace_ordered(this: Id, selector: Sel, index: usize, object: Id) {
    let is_there = runtime::send(this, "containsObject:", &[object]) & 0xFF != 0;
    if !is_there && !told(this, "replaceObjectIn{}AtIndex:withObject:", &[index, object]) {
        change_ordered(this, selector, index, object);
    }
}

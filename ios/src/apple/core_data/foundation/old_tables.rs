//! Foundation's old C way of making tables and walking through them (`NSCreateMapTable`, `NSEnumerateMapTable`...).
//!
//! Used by `super::register`. Uses `crate::apple::core_data::collections`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: C layouts, the callback sets Foundation offers, `register`, making and copying
//! tables, walking, and comparing. What is kept in a table is told apart by which callbacks a set has.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// `NSPointerFunctionsOptions`: objects kept, objects not kept, and plain numbers or addresses.
const KEPT_OBJECTS: usize = 0;
const LOOSE_OBJECTS: usize = 2;
const PLAIN: usize = 2 | 5 << 8;
/// Kept objects that are told apart by which one it is, not by what is in it.
const KEPT_BY_IDENTITY: usize = 2 << 8;

const KEY_SETS: &[(&str, usize)] = &[
    ("NSIntegerMapKeyCallBacks", PLAIN),
    ("NSIntMapKeyCallBacks", PLAIN),
    ("NSNonOwnedPointerMapKeyCallBacks", PLAIN),
    ("NSNonOwnedPointerOrNullMapKeyCallBacks", PLAIN),
    ("NSOwnedPointerMapKeyCallBacks", PLAIN),
    ("NSNonRetainedObjectMapKeyCallBacks", LOOSE_OBJECTS),
    ("NSObjectMapKeyCallBacks", KEPT_OBJECTS),
];
const VALUE_SETS: &[(&str, usize)] = &[
    ("NSIntegerMapValueCallBacks", PLAIN),
    ("NSIntMapValueCallBacks", PLAIN),
    ("NSNonOwnedPointerMapValueCallBacks", PLAIN),
    ("NSOwnedPointerMapValueCallBacks", PLAIN),
    ("NSNonRetainedObjectMapValueCallBacks", LOOSE_OBJECTS),
    ("NSObjectMapValueCallBacks", KEPT_OBJECTS),
];
const HASH_SETS: &[(&str, usize)] = &[
    ("NSIntegerHashCallBacks", PLAIN),
    ("NSIntHashCallBacks", PLAIN),
    ("NSNonOwnedPointerHashCallBacks", PLAIN),
    ("NSOwnedPointerHashCallBacks", PLAIN),
    ("NSPointerToStructHashCallBacks", PLAIN),
    ("NSNonRetainedObjectHashCallBacks", LOOSE_OBJECTS),
    ("NSOwnedObjectIdentityHashCallBacks", KEPT_BY_IDENTITY),
    ("NSObjectHashCallBacks", KEPT_OBJECTS),
];

/// `NSMapTableKeyCallBacks`, whose first five are also `NSHashTableCallBacks`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KeyCalls {
    hash: usize,
    is_equal: usize,
    retain: usize,
    release: usize,
    describe: usize,
    not_a_key: usize,
}

/// `NSMapTableValueCallBacks`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ValueCalls {
    retain: usize,
    release: usize,
    describe: usize,
}

/// `NSMapEnumerator` and `NSHashEnumerator`.
#[repr(C)]
struct Walk {
    next: usize,
    unused: usize,
    /// The pairs left to walk, as a boxed list; 0 once done.
    pairs: usize,
}

/// Registers the functions and callback sets.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("NSCreateMapTable", create_map as usize),
        ("NSCreateMapTableWithZone", create_map as usize),
        ("NSCopyMapTableWithZone", copy_table as usize),
        ("NSMapMember", map_member as usize),
        ("NSEnumerateMapTable", walk_map as usize),
        ("NSNextMapEnumeratorPair", next_pair as usize),
        ("NSEndMapTableEnumeration", end_walk as usize),
        ("NSCompareMapTables", same_maps as usize),
        ("NSStringFromMapTable", table_text as usize),
        ("NSCreateHashTable", create_hash as usize),
        ("NSCreateHashTableWithZone", create_hash as usize),
        ("NSCopyHashTableWithZone", copy_table as usize),
        ("NSEnumerateHashTable", walk_hash as usize),
        ("NSNextHashEnumeratorItem", next_item as usize),
        ("NSEndHashTableEnumeration", end_walk as usize),
        ("NSCompareHashTables", same_hashes as usize),
        ("NSStringFromHashTable", table_text as usize),
    ] {
        registry.function(name, function);
    }
    for &(name, options) in KEY_SETS.iter().chain(HASH_SETS) {
        registry.data(name, leak(key_calls(options)));
    }
    for &(name, options) in VALUE_SETS {
        let calls = key_calls(options);
        registry.data(
            name,
            leak(ValueCalls {
                retain: calls.retain,
                release: calls.release,
                describe: calls.describe,
            }),
        );
    }
}

fn key_calls(options: usize) -> KeyCalls {
    if options == PLAIN {
        return KeyCalls::default();
    }
    let mut calls = KeyCalls {
        describe: describe as usize,
        ..KeyCalls::default()
    };
    if options != KEPT_BY_IDENTITY {
        (calls.hash, calls.is_equal) = (hash as usize, is_equal as usize);
    }
    if options != LOOSE_OBJECTS {
        (calls.retain, calls.release) = (retain as usize, release as usize);
    }
    calls
}

extern "C" fn hash(_table: Id, object: Id) -> usize {
    runtime::send(object, "hash", &[])
}

extern "C" fn is_equal(_table: Id, one: Id, other: Id) -> bool {
    one == other || runtime::send(one, "isEqual:", &[other]) & 0xFF != 0
}

extern "C" fn retain(_table: Id, object: Id) {
    counted::keep(object);
}

extern "C" fn release(_table: Id, object: Id) {
    counted::release(object);
}

extern "C" fn describe(_table: Id, object: Id) -> Id {
    runtime::send(object, "description", &[])
}

// ----- Making and copying -----

/// What the callbacks say about how entries are held and told apart.
fn options_of(hash: usize, retain: usize) -> usize {
    match (hash != 0, retain != 0) {
        (true, true) => KEPT_OBJECTS,
        (true, false) => LOOSE_OBJECTS,
        (false, true) => KEPT_BY_IDENTITY,
        (false, false) => PLAIN,
    }
}

unsafe extern "C" fn create_map(keys: *const KeyCalls, values: *const ValueCalls, room: usize) -> Id {
    let (keys, values) = unsafe { (&*keys, &*values) };
    let value_options = if values.retain == 0 { PLAIN } else { KEPT_OBJECTS };
    let table = runtime::alloc_instance(runtime::class_named("NSMapTable"));
    let options = [options_of(keys.hash, keys.retain), value_options, room];
    runtime::send(table, "initWithKeyOptions:valueOptions:capacity:", &options)
}

unsafe extern "C" fn create_hash(calls: *const KeyCalls, room: usize) -> Id {
    let options = unsafe { options_of((*calls).hash, (*calls).retain) };
    let table = runtime::alloc_instance(runtime::class_named("NSHashTable"));
    runtime::send(table, "initWithOptions:capacity:", &[options, room])
}

extern "C" fn copy_table(table: Id, zone: usize) -> Id {
    runtime::send(table, "copyWithZone:", &[zone])
}

// ----- Walking -----

fn walk_through(pairs: Vec<(Id, Id)>) -> Walk {
    Walk {
        next: 0,
        unused: 0,
        pairs: Box::into_raw(Box::new(pairs)) as usize,
    }
}

fn next_of(walk: &mut Walk) -> Option<(Id, Id)> {
    if walk.pairs == 0 {
        return None;
    }
    let pairs = unsafe { &*(walk.pairs as *const Vec<(Id, Id)>) };
    let next = pairs.get(walk.next).copied();
    walk.next += 1;
    if next.is_none() {
        end_walk(walk);
    }
    next
}

extern "C" fn walk_map(table: Id) -> Walk {
    walk_through(collections::map_pairs(table))
}

extern "C" fn walk_hash(table: Id) -> Walk {
    walk_through(
        collections::hash_items(table)
            .into_iter()
            .map(|item| (item, 0))
            .collect(),
    )
}

unsafe extern "C" fn next_pair(walk: *mut Walk, key: *mut Id, value: *mut Id) -> bool {
    let Some(pair) = next_of(unsafe { &mut *walk }) else {
        return false;
    };
    for (place, part) in [(key, pair.0), (value, pair.1)] {
        if !place.is_null() {
            unsafe { *place = part };
        }
    }
    true
}

unsafe extern "C" fn next_item(walk: *mut Walk) -> Id {
    next_of(unsafe { &mut *walk }).map_or(0, |(item, _)| item)
}

extern "C" fn end_walk(walk: &mut Walk) {
    let pairs = std::mem::replace(&mut walk.pairs, 0);
    if pairs != 0 {
        drop(unsafe { Box::from_raw(pairs as *mut Vec<(Id, Id)>) });
    }
}

// ----- Comparing -----

/// Whether the table has the key; gives back the stored key and its value.
unsafe extern "C" fn map_member(table: Id, key: Id, stored: *mut Id, value: *mut Id) -> bool {
    let pairs = collections::map_pairs(table);
    let found = pairs.iter().find(|&&(known, _)| known == key).copied().or_else(|| {
        let value = runtime::send(table, "objectForKey:", &[key]);
        (value != 0).then_some((key, value))
    });
    let Some(pair) = found else {
        return false;
    };
    for (place, part) in [(stored, pair.0), (value, pair.1)] {
        if !place.is_null() {
            unsafe { *place = part };
        }
    }
    true
}

extern "C" fn same_maps(one: Id, other: Id) -> bool {
    let (pairs, others) = (collections::map_pairs(one), collections::map_pairs(other));
    let holds = |&(key, _): &(Id, Id)| unsafe { map_member(other, key, std::ptr::null_mut(), std::ptr::null_mut()) };
    pairs.len() == others.len() && pairs.iter().all(holds)
}

extern "C" fn same_hashes(one: Id, other: Id) -> bool {
    runtime::send(one, "isEqualToHashTable:", &[other]) & 0xFF != 0
}

extern "C" fn table_text(table: Id) -> Id {
    let count = runtime::send(table, "count", &[]);
    string::make(&format!("table of {count}"))
}

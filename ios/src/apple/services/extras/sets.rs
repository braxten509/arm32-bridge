//! Foundation `NSSet` and `NSMutableSet` stand-ins with value-equality deduplication.
//!
//! Used by `super::register`, `crate::apple::shared::object`, `crate::fw::{controls, gestures,
//! predicate}`, and `crate::apple::services::store_kit` via `set_from`.
//!
//! Uses `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{libc, mach}`, and `crate::apple::core_data::collections`.
//!
//! Main parts, in order: payload constants, public `set_from`, internal storage helpers and
//! `register`, variadic constructors, and Objective-C set query/mutation methods.

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const PAYLOAD_OFFSET: usize = 8;
const FAST_ENUMERATION_WORDS: usize = 8;

/// Creates a new `NSSet` containing the unique non-nil objects in `list`.
pub fn set_from(list: &[Id]) -> Id {
    let set = runtime::alloc_instance(runtime::class_named("NSSet"));
    for &item in list {
        add(set, item);
    }
    set
}

/// Registers `NSSet` and `NSMutableSet` classes and methods.
pub(super) fn register() {
    let set = define_class("NSSet", "NSObject", 16);
    let mutable = define_class("NSMutableSet", "NSSet", 16);
    class_methods(
        set,
        &[
            ("set", set_empty as usize),
            ("setWithObject:", set_with_object as usize),
            ("setWithArray:", set_with_array as usize),
            ("setWithSet:", set_with_set as usize),
            ("setWithObjects:", ios_set_with_objects as usize),
            ("setWithObjects:count:", set_with_objects_count as usize),
        ],
    );
    methods(
        set,
        &[
            ("init", set_init as usize),
            ("count", set_count as usize),
            ("containsObject:", set_contains as usize),
            ("member:", set_member as usize),
            ("anyObject", set_any as usize),
            ("allObjects", set_all as usize),
            ("objectEnumerator", set_enumerator as usize),
            ("copyWithZone:", set_copy as usize),
            ("mutableCopyWithZone:", set_mutable_copy as usize),
            ("countByEnumeratingWithState:objects:count:", set_enumerate as usize),
            ("initWithObjects:", ios_set_init_with_objects as usize),
            ("initWithArray:", set_init_with_array as usize),
            ("intersectsSet:", set_intersects as usize),
            ("isSubsetOfSet:", set_is_subset as usize),
            ("setByAddingObject:", set_adding as usize),
            ("setByAddingObjectsFromSet:", set_adding_set as usize),
            ("setByAddingObjectsFromArray:", set_adding_array as usize),
            ("objectsPassingTest:", set_objects_passing as usize),
            ("enumerateObjectsUsingBlock:", set_enumerate_block as usize),
        ],
    );
    class_methods(mutable, &[("setWithCapacity:", set_with_capacity as usize)]);
    methods(
        mutable,
        &[
            ("initWithCapacity:", set_init_capacity as usize),
            ("addObject:", set_add as usize),
            ("removeObject:", set_remove as usize),
            ("removeAllObjects", set_remove_all as usize),
            ("addObjectsFromArray:", set_add_from_array as usize),
            ("unionSet:", set_union as usize),
            ("minusSet:", set_minus as usize),
            ("intersectSet:", set_intersect as usize),
        ],
    );
}

// ----- NSSet / NSMutableSet: { isa, *mut Vec<Id> } (equal items kept once) -----

pub(super) fn items(object: Id) -> &'static mut Vec<Id> {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Vec<Id>;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Vec::new()));
        }
        &mut **slot
    }
}

fn same(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
}

fn add(set: Id, item: Id) {
    if item != 0 && !items(set).iter().any(|&entry| same(entry, item)) {
        // Kept, as Apple's set retains (shared/counted.rs; never let go).
        counted::keep(item);
        items(set).push(item);
    }
}

/// Removes matching members and releases 32-bit game objects among them.
fn remove_where(set: Id, gone: impl Fn(Id) -> bool) {
    let mut removed = Vec::new();
    items(set).retain(|&entry| {
        let out = gone(entry);
        if out {
            removed.push(entry);
        }
        !out
    });
    removed.iter().for_each(|&entry| counted::game_release(entry));
}

/// Creates a new `NSSet` containing the same retained members as `this`.
fn new_copy(this: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSSet"));
    *items(object) = items(this).clone();
    items(object).iter().for_each(|&entry| counted::keep(entry));
    object
}

fn nil_terminated(first: Id, varargs: *const u64) -> Vec<Id> {
    let mut list = Vec::new();
    if first == 0 {
        return list;
    }
    list.push(first);
    let mut index = 0;
    loop {
        let item = unsafe { *varargs.add(index) } as Id;
        if item == 0 {
            break;
        }
        list.push(item);
        index += 1;
    }
    list
}

crate::apple_system::libc::variadic!(ios_set_with_objects, 3, ios_set_with_objects_impl);
crate::apple_system::libc::variadic!(ios_set_init_with_objects, 3, ios_set_init_with_objects_impl);

#[no_mangle]
extern "C" fn ios_set_with_objects_impl(class: Class, _: Sel, first: Id, varargs: *const u64) -> Id {
    let object = runtime::alloc_instance(class);
    for item in nil_terminated(first, varargs) {
        add(object, item);
    }
    object
}

#[no_mangle]
extern "C" fn ios_set_init_with_objects_impl(this: Id, _: Sel, first: Id, varargs: *const u64) -> Id {
    for item in nil_terminated(first, varargs) {
        add(this, item);
    }
    this
}

extern "C" fn set_empty(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    items(object);
    object
}

extern "C" fn set_with_capacity(class: Class, selector: Sel, _capacity: usize) -> Id {
    set_empty(class, selector)
}

extern "C" fn set_init(this: Id, _: Sel) -> Id {
    items(this);
    this
}

extern "C" fn set_init_capacity(this: Id, _: Sel, _capacity: usize) -> Id {
    items(this);
    this
}

extern "C" fn set_with_object(class: Class, _: Sel, item: Id) -> Id {
    let object = runtime::alloc_instance(class);
    add(object, item);
    object
}

extern "C" fn set_with_array(class: Class, _: Sel, array: Id) -> Id {
    let object = runtime::alloc_instance(class);
    for item in collections::array_items(array) {
        add(object, item);
    }
    object
}

extern "C" fn set_with_set(class: Class, selector: Sel, other: Id) -> Id {
    let all = if other == 0 {
        collections::array_from(&[])
    } else {
        runtime::send(other, "allObjects", &[])
    };
    set_with_array(class, selector, all)
}

extern "C" fn set_count(this: Id, _: Sel) -> usize {
    items(this).len()
}

extern "C" fn set_contains(this: Id, _: Sel, item: Id) -> bool {
    items(this).iter().any(|&entry| same(entry, item))
}

extern "C" fn set_member(this: Id, _: Sel, item: Id) -> Id {
    items(this)
        .iter()
        .copied()
        .find(|&entry| same(entry, item))
        .unwrap_or(0)
}

extern "C" fn set_any(this: Id, _: Sel) -> Id {
    collections::hash_order(items(this)).first().copied().unwrap_or(0)
}

extern "C" fn set_all(this: Id, _: Sel) -> Id {
    collections::array_from(&collections::hash_order(items(this)))
}

extern "C" fn set_add(this: Id, _: Sel, item: Id) {
    add(this, item);
}

extern "C" fn set_remove(this: Id, _: Sel, item: Id) {
    remove_where(this, |entry| same(entry, item));
}

extern "C" fn set_remove_all(this: Id, _: Sel) {
    remove_where(this, |_| true);
}

extern "C" fn set_enumerator(this: Id, _: Sel) -> Id {
    collections::enumerator(collections::hash_order(items(this)))
}

/// An immutable set's copy is the set itself, as Apple's is.
extern "C" fn set_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let immutable = runtime::class_named("NSSet");
    if runtime::lock().class_of(this) == immutable {
        return this;
    }
    new_copy(this)
}

extern "C" fn set_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSMutableSet"));
    *items(object) = items(this).clone();
    items(object).iter().for_each(|&entry| counted::keep(entry));
    object
}

extern "C" fn set_enumerate(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    unsafe {
        let list = collections::hash_order(items(this));
        let start = (*state)[0];
        if start >= list.len() {
            return 0;
        }
        let count = (list.len() - start).min(length.max(1));
        for index in 0..count {
            *buffer.add(index) = list[start + index];
        }
        (*state)[0] = start + count;
        (*state)[1] = buffer as usize;
        (*state)[2] = (&(*state)[3]) as *const usize as usize;
        count
    }
}

extern "C" fn set_init_with_array(this: Id, _: Sel, array: Id) -> Id {
    for item in collections::array_items(array) {
        add(this, item);
    }
    this
}

extern "C" fn set_with_objects_count(class: Class, _: Sel, list: *const Id, count: usize) -> Id {
    let object = runtime::alloc_instance(class);
    for index in 0..count {
        add(object, unsafe { *list.add(index) });
    }
    object
}

extern "C" fn set_add_from_array(this: Id, _: Sel, array: Id) {
    for item in collections::array_items(array) {
        add(this, item);
    }
}

extern "C" fn set_union(this: Id, _: Sel, other: Id) {
    for item in items(other).clone() {
        add(this, item);
    }
}

extern "C" fn set_minus(this: Id, _: Sel, other: Id) {
    let remove = items(other).clone();
    remove_where(this, |entry| remove.iter().any(|&other_item| same(entry, other_item)));
}

extern "C" fn set_intersects(this: Id, _: Sel, other: Id) -> bool {
    items(this)
        .iter()
        .any(|&entry| items(other).iter().any(|&other_item| same(entry, other_item)))
}

extern "C" fn set_is_subset(this: Id, _: Sel, other: Id) -> bool {
    items(this)
        .iter()
        .all(|&entry| items(other).iter().any(|&other_item| same(entry, other_item)))
}

extern "C" fn set_adding(this: Id, _: Sel, item: Id) -> Id {
    let object = new_copy(this);
    add(object, item);
    object
}

extern "C" fn set_adding_set(this: Id, _: Sel, other: Id) -> Id {
    let object = new_copy(this);
    let more = if other == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(other, "allObjects", &[]))
    };
    more.into_iter().for_each(|item| add(object, item));
    object
}

extern "C" fn set_adding_array(this: Id, _: Sel, array: Id) -> Id {
    let object = new_copy(this);
    collections::array_items(array)
        .into_iter()
        .for_each(|item| add(object, item));
    object
}

extern "C" fn set_intersect(this: Id, _: Sel, other: Id) {
    let keep = if other == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(other, "allObjects", &[]))
    };
    remove_where(this, |entry| !keep.iter().any(|&kept| same(entry, kept)));
}

/// The members a test block (object, &stop) -> BOOL picks, as a new set.
extern "C" fn set_objects_passing(this: Id, _: Sel, block: usize) -> Id {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let result = set_empty(runtime::class_named("NSSet"), 0);
    let mut stop = 0u8;
    for item in items(this).clone() {
        if invoke(block, item, &mut stop) != 0 {
            add(result, item);
        }
        if stop != 0 {
            break;
        }
    }
    result
}

extern "C" fn set_enumerate_block(this: Id, _: Sel, block: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for item in items(this).clone() {
        invoke(block, item, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

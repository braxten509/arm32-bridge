//! Foundation `NSCountedSet` stand-in storing per-element multiplicities on top of `NSMutableSet`.
//!
//! Used by `super::sets`. Uses `super::sets`, `core_data::collections`, `shared::object`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: multiplicity table, class registration, and Objective-C method handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::sets::{end_counted_set, insert_or_existing, remove, set_member, set_remove_all};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Per-element multiplicities for `NSCountedSet` instances keyed by `(set_id, stored_item_id)`.
static COUNTED_SET_COUNTS: Mutex<Option<HashMap<Id, HashMap<Id, usize>>>> = Mutex::new(None);

/// Registers the `NSCountedSet` class and its Objective-C methods.
pub(super) fn register() -> Class {
    let counted_set = define_class("NSCountedSet", "NSMutableSet", 16);
    sweeper::sweep_releasing_class(counted_set, clean_up_counted_set);
    class_methods(
        counted_set,
        &[
            ("setWithArray:", counted_set_with_array as usize),
            ("setWithObjects:count:", counted_set_with_objects_count as usize),
        ],
    );
    methods(
        counted_set,
        &[
            ("initWithArray:", counted_set_init_with_array as usize),
            ("initWithObjects:count:", counted_set_init_with_objects_count as usize),
            ("addObjectsFromArray:", counted_set_add_from_array as usize),
            ("countForObject:", counted_set_count_for as usize),
            ("addObject:", counted_set_add as usize),
            ("removeObject:", counted_set_remove as usize),
            ("removeAllObjects", counted_set_remove_all as usize),
        ],
    );
    counted_set
}

fn clean_up_counted_set(this: Id) {
    if let Some(map) = COUNTED_SET_COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&this);
    }
    end_counted_set(this);
}

extern "C" fn counted_set_with_array(class: Class, selector: Sel, array: Id) -> Id {
    counted::autorelease(counted_set_init_with_array(
        runtime::alloc_instance(class),
        selector,
        array,
    ))
}

extern "C" fn counted_set_init_with_array(this: Id, _: Sel, array: Id) -> Id {
    for item in collections::array_items(array) {
        counted_set_add(this, 0, item);
    }
    this
}

extern "C" fn counted_set_with_objects_count(class: Class, selector: Sel, list: *const Id, count: usize) -> Id {
    counted::autorelease(counted_set_init_with_objects_count(
        runtime::alloc_instance(class),
        selector,
        list,
        count,
    ))
}

extern "C" fn counted_set_init_with_objects_count(this: Id, _: Sel, list: *const Id, count: usize) -> Id {
    if !list.is_null() {
        for index in 0..count {
            counted_set_add(this, 0, unsafe { *list.add(index) });
        }
    }
    this
}

extern "C" fn counted_set_add_from_array(this: Id, _: Sel, array: Id) {
    for item in collections::array_items(array) {
        counted_set_add(this, 0, item);
    }
}

extern "C" fn counted_set_count_for(this: Id, _: Sel, item: Id) -> usize {
    if item == 0 {
        return 0;
    }
    let stored = set_member(this, 0, item);
    if stored == 0 {
        return 0;
    }
    COUNTED_SET_COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|counts| counts.get(&stored).copied())
        .unwrap_or(1)
}

extern "C" fn counted_set_add(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    let existing = insert_or_existing(this, item);
    let mut guard = COUNTED_SET_COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let counts = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
    match existing {
        None => {
            counts.insert(item, 1);
        }
        Some(stored) => {
            *counts.entry(stored).or_insert(1) += 1;
        }
    }
}

extern "C" fn counted_set_remove(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    let stored = set_member(this, 0, item);
    if stored == 0 {
        return;
    }
    let drop_member = {
        let mut guard = COUNTED_SET_COUNTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let counts = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
        match counts.get_mut(&stored) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            _ => {
                counts.remove(&stored);
                true
            }
        }
    };
    if drop_member {
        remove(this, stored);
    }
}

extern "C" fn counted_set_remove_all(this: Id, selector: Sel) {
    if let Some(map) = COUNTED_SET_COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&this);
    }
    set_remove_all(this, selector);
}

//! `NSSortDescriptor` ordering by key path, selector, or block comparator, plus collection sorting.
//!
//! Used by `super::mod` (which re-exports `sorted_by`) and `super::register`. Uses
//! `super::{classes, evaluate, return_self, PAYLOAD_OFFSET}`, `crate::apple::core_data`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `SortDescriptor` state struct, public `sorted_by`, `register`, state and
//! comparison helpers, `NSSortDescriptor` Objective-C methods, and collection sort methods.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;

use super::evaluate::compare_values;
use super::{classes, return_self, PAYLOAD_OFFSET};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::block_copy;

struct SortDescriptor {
    key: Id,
    ascending: bool,
    selector: Sel,
    comparator: usize,
}

/// Stably sorts `list` according to an `NSArray` of `NSSortDescriptor` objects. Each object is asked for a value
/// once at most.
pub fn sorted_by(list: Vec<Id>, descriptors: Id) -> Vec<Id> {
    let descriptors = collections::array_items(descriptors);
    let values: Vec<RefCell<HashMap<usize, Id>>> = descriptors.iter().map(|_| RefCell::default()).collect();
    let value = |which: usize, key: Id, place: usize| {
        let known = values[which].borrow().get(&place).copied();
        known.unwrap_or_else(|| {
            let value = key_value(list[place], key);
            values[which].borrow_mut().insert(place, value);
            value
        })
    };
    let places = collections::merge_sort((0..list.len()).collect(), &mut |left, right| {
        for (which, &descriptor) in descriptors.iter().enumerate() {
            let order = match sort_of(descriptor).filter(|_| !has_own_order(descriptor)) {
                Some(state) => order_values(state, value(which, state.key, left), value(which, state.key, right)),
                None => compare_by(descriptor, list[left], list[right]),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        Ordering::Equal
    });
    places.into_iter().map(|place| list[place]).collect()
}

/// Registers `NSSortDescriptor` methods and collection sorting selectors on arrays and sets.
pub(super) fn register(sort_class: Class) {
    class_methods(
        sort_class,
        &[
            ("sortDescriptorWithKey:ascending:", sort_with as usize),
            ("sortDescriptorWithKey:ascending:selector:", sort_with_selector as usize),
            (
                "sortDescriptorWithKey:ascending:comparator:",
                sort_with_comparator as usize,
            ),
        ],
    );
    methods(
        sort_class,
        &[
            ("initWithKey:ascending:", sort_init as usize),
            ("initWithKey:ascending:selector:", sort_init_selector as usize),
            ("initWithKey:ascending:comparator:", sort_init_comparator as usize),
            ("key", sort_key as usize),
            ("ascending", sort_ascending as usize),
            ("selector", sort_selector as usize),
            ("reversedSortDescriptor", sort_reversed as usize),
            ("compareObject:toObject:", sort_compare as usize),
            ("description", sort_description as usize),
            ("copyWithZone:", return_self as usize),
        ],
    );
    methods(
        runtime::class_named("NSArray"),
        &[("sortedArrayUsingDescriptors:", array_sorted_descriptors as usize)],
    );
    methods(
        runtime::class_named("NSMutableArray"),
        &[("sortUsingDescriptors:", array_sort_descriptors as usize)],
    );
    methods(
        runtime::class_named("NSSet"),
        &[("sortedArrayUsingDescriptors:", set_sorted_descriptors as usize)],
    );
}

fn sort_of(object: Id) -> Option<&'static SortDescriptor> {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const *const SortDescriptor)).as_ref() }
}

fn set_sort(object: Id, key: Id, ascending: u8, selector: Sel, comparator: usize) -> Id {
    let key = if key == 0 { 0 } else { runtime::send(key, "copy", &[]) };
    counted::keep(key);
    let comparator = if comparator == 0 {
        0
    } else {
        block_copy(comparator as *mut _) as usize
    };
    let state = SortDescriptor {
        key,
        ascending: ascending != 0,
        selector,
        comparator,
    };
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut SortDescriptor) = Box::into_raw(Box::new(state)) };
    object
}

/// Whether a game's own kind of descriptor compares objects itself.
fn has_own_order(descriptor: Id) -> bool {
    runtime::imp_for(descriptor, runtime::sel("compareObject:toObject:")) != Some(sort_compare as usize)
}

/// What an object is sorted by.
fn key_value(object: Id, key: Id) -> Id {
    if key == 0 || object == 0 {
        object
    } else {
        runtime::send(object, "valueForKeyPath:", &[key])
    }
}

/// Orders two objects by one descriptor.
fn compare_by(descriptor: Id, left: Id, right: Id) -> Ordering {
    match sort_of(descriptor).filter(|_| !has_own_order(descriptor)) {
        Some(state) => order_values(state, key_value(left, state.key), key_value(right, state.key)),
        None => collections::comparison(runtime::send(descriptor, "compareObject:toObject:", &[left, right])),
    }
}

/// Orders two values by a descriptor's comparator block, selector, or `-compare:`.
fn order_values(state: &SortDescriptor, x: Id, y: Id) -> Ordering {
    let order = match (x, y) {
        (0, 0) => Ordering::Equal,
        (0, _) => Ordering::Less,
        (_, 0) => Ordering::Greater,
        _ if state.comparator != 0 => collections::compare_with_block(x, y, state.comparator),
        _ if state.selector != 0 => collections::compare_with_selector(x, y, state.selector),
        _ => compare_values(x, y, 0).unwrap_or(Ordering::Equal),
    };
    if state.ascending {
        order
    } else {
        order.reverse()
    }
}

extern "C" fn sort_init(this: Id, _selector: Sel, key: Id, ascending: u8) -> Id {
    set_sort(this, key, ascending, 0, 0)
}

extern "C" fn sort_init_selector(this: Id, _selector: Sel, key: Id, ascending: u8, selector: Sel) -> Id {
    set_sort(this, key, ascending, selector, 0)
}

extern "C" fn sort_init_comparator(this: Id, _selector: Sel, key: Id, ascending: u8, comparator: usize) -> Id {
    set_sort(this, key, ascending, 0, comparator)
}

extern "C" fn sort_with(class: Class, _selector: Sel, key: Id, ascending: u8) -> Id {
    counted::autorelease(set_sort(runtime::alloc_instance(class), key, ascending, 0, 0))
}

extern "C" fn sort_with_selector(class: Class, _selector: Sel, key: Id, ascending: u8, selector: Sel) -> Id {
    counted::autorelease(set_sort(runtime::alloc_instance(class), key, ascending, selector, 0))
}

extern "C" fn sort_with_comparator(class: Class, _selector: Sel, key: Id, ascending: u8, comparator: usize) -> Id {
    counted::autorelease(set_sort(runtime::alloc_instance(class), key, ascending, 0, comparator))
}

extern "C" fn sort_key(this: Id, _selector: Sel) -> Id {
    sort_of(this).map_or(0, |state| state.key)
}

extern "C" fn sort_ascending(this: Id, _selector: Sel) -> bool {
    sort_of(this).is_none_or(|state| state.ascending)
}

extern "C" fn sort_selector(this: Id, _selector: Sel) -> Sel {
    sort_of(this).map_or(0, |state| state.selector)
}

/// `(key, ascending, YES, compare:)`; a block prints as its address.
extern "C" fn sort_description(this: Id, _selector: Sel) -> Id {
    let Some(state) = sort_of(this) else {
        return string::hand_out("(null)");
    };
    let direction = if state.ascending {
        "ascending, YES"
    } else {
        "descending, NO"
    };
    let order = match (state.comparator, state.selector) {
        (0, 0) => "compare:".to_string(),
        (0, selector) => lock().sel_name(selector),
        (block, _) => format!("<block: {block:#x}>"),
    };
    string::hand_out(&format!("({}, {direction}, {order})", string::describe(state.key)))
}

extern "C" fn sort_reversed(this: Id, _selector: Sel) -> Id {
    match sort_of(this) {
        Some(state) => counted::autorelease(set_sort(
            runtime::alloc_instance(classes().sort),
            state.key,
            (!state.ascending) as u8,
            state.selector,
            state.comparator,
        )),
        None => this,
    }
}

extern "C" fn sort_compare(this: Id, _selector: Sel, left: Id, right: Id) -> isize {
    let order = sort_of(this).map_or(Ordering::Equal, |state| {
        order_values(state, key_value(left, state.key), key_value(right, state.key))
    });
    match order {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

extern "C" fn array_sorted_descriptors(this: Id, _selector: Sel, descriptors: Id) -> Id {
    collections::array_autoreleased(&sorted_by(collections::array_items(this), descriptors))
}

extern "C" fn array_sort_descriptors(this: Id, _selector: Sel, descriptors: Id) {
    let sorted = sorted_by(collections::array_items(this), descriptors);
    collections::set_array_items(this, sorted);
}

extern "C" fn set_sorted_descriptors(this: Id, _selector: Sel, descriptors: Id) -> Id {
    collections::array_autoreleased(&sorted_by(
        collections::array_items(runtime::send(this, "allObjects", &[])),
        descriptors,
    ))
}

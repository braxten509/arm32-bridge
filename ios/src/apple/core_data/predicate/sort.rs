//! `NSSortDescriptor` ordering by key path, selector, or block comparator, plus collection sorting.
//!
//! Used by `super::mod` (which re-exports `sorted_by`) and `super::register`. Uses
//! `super::{classes, evaluate, return_self, PAYLOAD_OFFSET}`, `crate::apple::core_data`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `SortDescriptor` state struct, public `sorted_by`, `register`, state and
//! comparison helpers, `NSSortDescriptor` Objective-C methods, and collection sort methods.

use std::cmp::Ordering;

use super::evaluate::{compare_values, key_path_value};
use super::{classes, return_self, PAYLOAD_OFFSET};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

struct SortDescriptor {
    key: Id,
    ascending: bool,
    selector: Sel,
    comparator: usize,
}

/// Stably sorts `list` according to an `NSArray` of `NSSortDescriptor` objects.
pub fn sorted_by(mut list: Vec<Id>, descriptors: Id) -> Vec<Id> {
    let descriptors = collections::array_items(descriptors);
    list.sort_by(|&left, &right| {
        descriptors
            .iter()
            .map(|&descriptor| compare_by(descriptor, left, right))
            .find(|ordering| *ordering != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    });
    list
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

/// Orders two objects by one descriptor's key path, comparator block, selector, or `-compare:`.
fn compare_by(descriptor: Id, left: Id, right: Id) -> Ordering {
    let Some(state) = sort_of(descriptor) else {
        return (runtime::send(descriptor, "compareObject:toObject:", &[left, right]) as isize).cmp(&0);
    };
    let (x, y) = if state.key == 0 {
        (left, right)
    } else {
        (
            key_path_value(left, &string::get(state.key)),
            key_path_value(right, &string::get(state.key)),
        )
    };
    let order = match (x, y) {
        (0, 0) => Ordering::Equal,
        (0, _) => Ordering::Less,
        (_, 0) => Ordering::Greater,
        _ if state.comparator != 0 => {
            let header = state.comparator as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, Id) -> isize = unsafe { std::mem::transmute((*header).invoke) };
            invoke(state.comparator, x, y).cmp(&0)
        }
        _ if state.selector != 0 => {
            let name = lock().sel_name(state.selector);
            (runtime::send(x, &name, &[y]) as isize).cmp(&0)
        }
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
    set_sort(runtime::alloc_instance(class), key, ascending, 0, 0)
}

extern "C" fn sort_with_selector(class: Class, _selector: Sel, key: Id, ascending: u8, selector: Sel) -> Id {
    set_sort(runtime::alloc_instance(class), key, ascending, selector, 0)
}

extern "C" fn sort_with_comparator(class: Class, _selector: Sel, key: Id, ascending: u8, comparator: usize) -> Id {
    set_sort(runtime::alloc_instance(class), key, ascending, 0, comparator)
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
        return string::make("(null)");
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
    string::make(&format!("({}, {direction}, {order})", string::describe(state.key)))
}

extern "C" fn sort_reversed(this: Id, _selector: Sel) -> Id {
    match sort_of(this) {
        Some(state) => set_sort(
            runtime::alloc_instance(classes().sort),
            state.key,
            (!state.ascending) as u8,
            state.selector,
            state.comparator,
        ),
        None => this,
    }
}

extern "C" fn sort_compare(this: Id, _selector: Sel, left: Id, right: Id) -> isize {
    match compare_by(this, left, right) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

extern "C" fn array_sorted_descriptors(this: Id, _selector: Sel, descriptors: Id) -> Id {
    collections::array_from(&sorted_by(collections::array_items(this), descriptors))
}

extern "C" fn array_sort_descriptors(this: Id, _selector: Sel, descriptors: Id) {
    let sorted = sorted_by(collections::array_items(this), descriptors);
    collections::set_array_items(this, sorted);
}

extern "C" fn set_sorted_descriptors(this: Id, _selector: Sel, descriptors: Id) -> Id {
    collections::array_from(&sorted_by(
        collections::array_items(runtime::send(this, "allObjects", &[])),
        descriptors,
    ))
}

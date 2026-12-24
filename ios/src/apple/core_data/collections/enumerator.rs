//! `NSEnumerator` stand-in and enumerator factories for `NSArray` and `NSDictionary`.
//!
//! Used by `super::register` to define `NSEnumerator` and attach `objectEnumerator`,
//! `reverseObjectEnumerator`, and `keyEnumerator`, and exported via `super::enumerator` for
//! callers constructing custom enumerators (such as `NSSet`).
//!
//! Uses `super::{array, dictionary, hash_order}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: class static, public `enumerator`, sibling `register`, `NSEnumerator`
//! methods, and array/dictionary enumerator getters.

use std::sync::OnceLock;

use super::array::{array_from, array_items};
use super::dictionary::{dictionary_pairs, pairs};
use super::hash_order::hash_order;
use super::{COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::self_counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static ENUMERATOR_CLASS: OnceLock<Class> = OnceLock::new();

/// Allocates an `NSEnumerator` walking `list` from index 0.
///
/// Entries that count for themselves stay until the pool drains: a class with storage of its own
/// may have made them only for this list.
pub fn enumerator(list: Vec<Id>) -> Id {
    list.iter().for_each(|&item| self_counted::keep_for_pool(item));
    let object = runtime::alloc_instance(*ENUMERATOR_CLASS.get().unwrap());
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut (Vec<Id>, usize)) = Box::into_raw(Box::new((list, 0))) };
    object
}

pub(super) fn register(array: Class, dictionary: Class) {
    let enumerator_class = define_class("NSEnumerator", "NSObject", COLLECTION_INSTANCE_SIZE);
    ENUMERATOR_CLASS.set(enumerator_class).ok();
    methods(
        enumerator_class,
        &[
            ("nextObject", enumerator_next as usize),
            ("allObjects", enumerator_all as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                enumerator_enumerate as usize,
            ),
        ],
    );
    methods(
        array,
        &[
            ("objectEnumerator", array_object_enumerator as usize),
            ("reverseObjectEnumerator", array_reverse_enumerator as usize),
        ],
    );
    methods(
        dictionary,
        &[
            ("keyEnumerator", dictionary_key_enumerator as usize),
            ("objectEnumerator", dictionary_object_enumerator as usize),
        ],
    );
}

fn enumerator_state(object: Id) -> &'static mut (Vec<Id>, usize) {
    unsafe { &mut **((object + PAYLOAD_OFFSET) as *mut *mut (Vec<Id>, usize)) }
}

extern "C" fn enumerator_next(this: Id, _: Sel) -> Id {
    let state = enumerator_state(this);
    let item = state.0.get(state.1).copied().unwrap_or(0);
    state.1 += 1;
    item
}

extern "C" fn enumerator_all(this: Id, _: Sel) -> Id {
    let state = enumerator_state(this);
    let rest = state.0.get(state.1..).unwrap_or(&[]).to_vec();
    state.1 = state.0.len();
    array_from(&rest)
}

extern "C" fn enumerator_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    let items = enumerator_state(this);
    let mut count = 0;
    while count < length.max(1) && items.1 < items.0.len() {
        unsafe { *buffer.add(count) = items.0[items.1] };
        items.1 += 1;
        count += 1;
    }
    unsafe {
        (*state)[1] = buffer as usize;
        (*state)[2] = (&(*state)[3]) as *const usize as usize;
    }
    count
}

extern "C" fn array_object_enumerator(this: Id, _: Sel) -> Id {
    enumerator(array_items(this))
}

extern "C" fn array_reverse_enumerator(this: Id, _: Sel) -> Id {
    let mut list = array_items(this);
    list.reverse();
    enumerator(list)
}

/// Enumerates keys directly from our own storage (subclasses with custom storage override it).
extern "C" fn dictionary_key_enumerator(this: Id, _: Sel) -> Id {
    enumerator(hash_order(&pairs(this).iter().map(|(key, _)| *key).collect::<Vec<_>>()))
}

extern "C" fn dictionary_object_enumerator(this: Id, _: Sel) -> Id {
    enumerator(dictionary_pairs(this).into_iter().map(|(_, value)| value).collect())
}

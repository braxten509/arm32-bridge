//! The parts of Metal's descriptors: objects and numbered lists made when first asked for, and copies.
//!
//! Used by `super::{pipeline_descriptors, pass_descriptors, pipelines, render_encoder}`. A setter
//! keeps a copy and a copied descriptor has parts of its own, so the game may go on changing the
//! object it handed over.
//!
//! Uses `crate::apple::shared::{counted, object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the numbered lists, `ensure_child_object`, `set_copy`, and `allow_copies`.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::alloc_tracked;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object, stored_properties};
use crate::apple_objects::runtime::{self, Id, Sel};

/// A numbered list: the class of its elements, and those made so far (0 for the others).
type Elements = (&'static str, Vec<Id>);

fn lists() -> MutexGuard<'static, HashMap<Id, Elements>> {
    static LISTS: OnceLock<Mutex<HashMap<Id, Elements>>> = OnceLock::new();
    LISTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The list `owner` holds under `key`, made on first use with places for `capacity` elements.
pub(super) fn ensure_child_array(
    owner: Id,
    key: &'static str,
    list_class: &str,
    element_class: &'static str,
    capacity: usize,
) -> Id {
    if let Some(existing) = property_get(owner, key).filter(|&existing| existing != 0) {
        return existing as Id;
    }
    let list = new_list(runtime::class_named(list_class), (element_class, vec![0; capacity]));
    property_set_object(owner, key, list);
    counted::release(list);
    list
}

fn new_list(class: runtime::Class, elements: Elements) -> Id {
    let list = runtime::alloc_instance(class);
    lists().insert(list, elements);
    counted::track(list, free_list);
    list
}

fn free_list(list: Id) {
    // The lock must be free while elements end: ending one releases whatever it holds.
    let removed = lists().remove(&list);
    for element in removed.into_iter().flat_map(|(_, elements)| elements) {
        counted::release(element);
    }
}

/// The element at `index` if it was made already, or 0.
pub(super) fn array_slot_existing(list: Id, index: usize) -> Id {
    lists()
        .get(&list)
        .and_then(|(_, elements)| elements.get(index).copied())
        .unwrap_or(0)
}

/// `-objectAtIndexedSubscript:` of every list: an element is made when first asked for.
pub(super) extern "C" fn array_object_at_indexed_subscript(this: Id, _: Sel, index: usize) -> Id {
    let mut lists = lists();
    let Some((element_class, elements)) = lists.get_mut(&this) else {
        return 0;
    };
    let Some(place) = elements.get_mut(index) else {
        return 0;
    };
    if *place == 0 {
        *place = alloc_tracked(element_class);
    }
    *place
}

/// `-setObject:atIndexedSubscript:` of every list; nil brings the default back.
pub(super) extern "C" fn array_set_object_at_indexed_subscript(this: Id, _: Sel, object: Id, index: usize) {
    let own = own_copy(object);
    let old = match lists().get_mut(&this).and_then(|(_, elements)| elements.get_mut(index)) {
        Some(place) => std::mem::replace(place, own),
        None => own,
    };
    counted::release(old);
}

/// The object `owner` holds under `key`, made on first use.
pub(super) fn ensure_child_object(owner: Id, key: &'static str, class_name: &str) -> Id {
    if let Some(existing) = property_get(owner, key).filter(|&existing| existing != 0) {
        return existing as Id;
    }
    let created = alloc_tracked(class_name);
    property_set_object(owner, key, created);
    counted::release(created);
    created
}

/// Keeps a copy of a descriptor under `key`; nil brings the default back.
pub(super) fn set_copy(owner: Id, key: &'static str, value: Id) {
    let own = own_copy(value);
    property_set_object(owner, key, own);
    counted::release(own);
}

fn own_copy(object: Id) -> Id {
    if object == 0 {
        0
    } else {
        runtime::send(object, "copy", &[])
    }
}

/// Gives descriptor classes whose settings are all stored properties their `-copyWithZone:`.
pub(super) fn allow_copies(class_names: &[&str]) {
    for name in class_names {
        methods(
            runtime::class_named(name),
            &[("copyWithZone:", copy_descriptor as usize)],
        );
    }
}

/// A new descriptor with the same settings and parts of its own; functions, textures and buffers
/// are shared.
extern "C" fn copy_descriptor(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copy = runtime::alloc_instance(class);
    counted::track(copy, |_| {});
    for (key, value, held) in stored_properties(this) {
        let part = value as Id;
        if !held {
            property_set(copy, key, value);
        } else if let Some(own) = copy_of_part(part) {
            property_set_object(copy, key, own);
            counted::release(own);
        } else {
            property_set_object(copy, key, part);
        }
    }
    copy
}

fn copy_of_part(part: Id) -> Option<Id> {
    if part == 0 {
        return None;
    }
    let elements = lists().get(&part).cloned();
    if let Some((element_class, elements)) = elements {
        let own = elements.into_iter().map(own_copy).collect();
        let class = runtime::lock().class_of(part);
        return Some(new_list(class, (element_class, own)));
    }
    let constant_values = runtime::class_named("MTLFunctionConstantValues");
    let copies = runtime::imp_for(part, runtime::sel("copyWithZone:")) == Some(copy_descriptor as usize)
        || (constant_values != 0 && runtime::is_kind_of(part, constant_values));
    copies.then(|| own_copy(part))
}

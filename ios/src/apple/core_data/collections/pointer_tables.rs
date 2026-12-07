//! Foundation `NSHashTable` and `NSMapTable` pointer/object collection stand-ins.
//!
//! Registered by `super::register` at startup so games referencing `NSHashTable` or `NSMapTable`
//! (with strong, weak, or pointer-personality options) work cleanly across 64-bit and 32-bit iOS.
//!
//! Uses `super::{array, dictionary, enumerator}` helpers, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `NSPointerFunctions` option constants, state types, `register`,
//! `NSHashTable` handlers, and `NSMapTable` handlers.

use super::array::array_from;
use super::dictionary::dictionary_from;
use super::enumerator::enumerator;
use super::{keys_equal, COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OPTION_OBJECT_POINTER_PERSONALITY: usize = 512;
const OPTION_WEAK_MEMORY: usize = 5;
const OPTION_STRONG_MEMORY: usize = 0;
const MEMORY_MASK: usize = 0xFF;
const FAST_ENUMERATION_WORDS: usize = 8;

struct HashTableState {
    options: usize,
    items: Vec<Id>,
}

struct MapTableState {
    key_options: usize,
    value_options: usize,
    pairs: Vec<(Id, Id)>,
}

/// Registers `NSHashTable` and `NSMapTable` classes and Objective-C methods.
pub(super) fn register() {
    let hash_table = define_class("NSHashTable", "NSObject", COLLECTION_INSTANCE_SIZE);
    class_methods(
        hash_table,
        &[
            ("hashTableWithOptions:", hash_with_options as usize),
            ("hashTableWithWeakObjects", hash_weak as usize),
            ("weakObjectsHashTable", hash_weak as usize),
        ],
    );
    methods(
        hash_table,
        &[
            ("init", hash_init as usize),
            ("initWithOptions:capacity:", hash_init_options as usize),
            ("count", hash_count as usize),
            ("allObjects", hash_all_objects as usize),
            ("anyObject", hash_any_object as usize),
            ("containsObject:", hash_contains as usize),
            ("member:", hash_member as usize),
            ("addObject:", hash_add as usize),
            ("removeObject:", hash_remove as usize),
            ("removeAllObjects", hash_remove_all as usize),
            ("objectEnumerator", hash_enumerator as usize),
            ("setRepresentation", hash_set_representation as usize),
            ("copyWithZone:", hash_copy as usize),
            ("intersectsHashTable:", hash_intersects as usize),
            ("isEqualToHashTable:", hash_is_equal as usize),
            ("isSubsetOfHashTable:", hash_is_subset as usize),
            ("intersectHashTable:", hash_intersect as usize),
            ("unionHashTable:", hash_union as usize),
            ("minusHashTable:", hash_minus as usize),
            ("countByEnumeratingWithState:objects:count:", hash_fast_enum as usize),
        ],
    );

    let map_table = define_class("NSMapTable", "NSObject", COLLECTION_INSTANCE_SIZE);
    class_methods(
        map_table,
        &[
            ("mapTableWithKeyOptions:valueOptions:", map_with_options as usize),
            ("strongToStrongObjectsMapTable", map_strong_to_strong as usize),
            ("mapTableWithStrongToStrongObjects", map_strong_to_strong as usize),
            ("weakToStrongObjectsMapTable", map_weak_to_strong as usize),
            ("mapTableWithWeakToStrongObjects", map_weak_to_strong as usize),
            ("strongToWeakObjectsMapTable", map_strong_to_weak as usize),
            ("mapTableWithStrongToWeakObjects", map_strong_to_weak as usize),
            ("weakToWeakObjectsMapTable", map_weak_to_weak as usize),
            ("mapTableWithWeakToWeakObjects", map_weak_to_weak as usize),
        ],
    );
    methods(
        map_table,
        &[
            ("init", map_init as usize),
            ("initWithKeyOptions:valueOptions:capacity:", map_init_options as usize),
            ("count", map_count as usize),
            ("objectForKey:", map_object_for_key as usize),
            ("setObject:forKey:", map_set_object as usize),
            ("removeObjectForKey:", map_remove_key as usize),
            ("removeAllObjects", map_remove_all as usize),
            ("keyEnumerator", map_key_enumerator as usize),
            ("objectEnumerator", map_object_enumerator as usize),
            ("dictionaryRepresentation", map_dictionary_representation as usize),
            ("copyWithZone:", map_copy as usize),
            ("countByEnumeratingWithState:objects:count:", map_fast_enum as usize),
        ],
    );
}

fn is_strong(options: usize) -> bool {
    (options & MEMORY_MASK) == OPTION_STRONG_MEMORY
}

fn same_by_options(options: usize, first: Id, second: Id) -> bool {
    if options & OPTION_OBJECT_POINTER_PERSONALITY != 0 {
        first == second
    } else {
        keys_equal(first, second)
    }
}

fn hash_state(object: Id) -> &'static mut HashTableState {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut HashTableState;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(HashTableState {
                options: OPTION_STRONG_MEMORY,
                items: Vec::new(),
            }));
        }
        &mut **slot
    }
}

fn map_state(object: Id) -> &'static mut MapTableState {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut MapTableState;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(MapTableState {
                key_options: OPTION_STRONG_MEMORY,
                value_options: OPTION_STRONG_MEMORY,
                pairs: Vec::new(),
            }));
        }
        &mut **slot
    }
}

extern "C" fn hash_with_options(class: Class, _: Sel, options: usize) -> Id {
    let object = runtime::alloc_instance(class);
    hash_state(object).options = options;
    object
}

extern "C" fn hash_weak(class: Class, selector: Sel) -> Id {
    hash_with_options(class, selector, OPTION_WEAK_MEMORY)
}

extern "C" fn hash_init(this: Id, _: Sel) -> Id {
    hash_state(this);
    this
}

extern "C" fn hash_init_options(this: Id, _: Sel, options: usize, _capacity: usize) -> Id {
    hash_state(this).options = options;
    this
}

extern "C" fn hash_count(this: Id, _: Sel) -> usize {
    hash_state(this).items.len()
}

extern "C" fn hash_all_objects(this: Id, _: Sel) -> Id {
    array_from(&hash_state(this).items)
}

extern "C" fn hash_any_object(this: Id, _: Sel) -> Id {
    hash_state(this).items.first().copied().unwrap_or(0)
}

extern "C" fn hash_member(this: Id, _: Sel, item: Id) -> Id {
    if item == 0 {
        return 0;
    }
    let options = hash_state(this).options;
    let snapshot = hash_state(this).items.clone();
    snapshot
        .into_iter()
        .find(|&existing| same_by_options(options, existing, item))
        .unwrap_or(0)
}

extern "C" fn hash_contains(this: Id, selector: Sel, item: Id) -> bool {
    hash_member(this, selector, item) != 0
}

extern "C" fn hash_add(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    let options = hash_state(this).options;
    let snapshot = hash_state(this).items.clone();
    if !snapshot
        .iter()
        .any(|&existing| same_by_options(options, existing, item))
    {
        if is_strong(options) {
            counted::keep(item);
        }
        hash_state(this).items.push(item);
    }
}

extern "C" fn hash_remove(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    let options = hash_state(this).options;
    let position = hash_state(this)
        .items
        .clone()
        .into_iter()
        .position(|existing| same_by_options(options, existing, item));
    if let Some(index) = position {
        let removed = hash_state(this).items.remove(index);
        if is_strong(options) {
            counted::game_release(removed);
        }
    }
}

extern "C" fn hash_remove_all(this: Id, _: Sel) {
    let state = hash_state(this);
    let strong = is_strong(state.options);
    let removed = std::mem::take(&mut state.items);
    if strong {
        for item in removed {
            counted::game_release(item);
        }
    }
}

extern "C" fn hash_enumerator(this: Id, _: Sel) -> Id {
    enumerator(hash_state(this).items.clone())
}

extern "C" fn hash_set_representation(this: Id, _: Sel) -> Id {
    extras::set_from(&hash_state(this).items)
}

extern "C" fn hash_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let options = hash_state(this).options;
    let copy = hash_with_options(runtime::class_named("NSHashTable"), 0, options);
    for item in hash_state(this).items.clone() {
        hash_add(copy, 0, item);
    }
    copy
}

extern "C" fn hash_intersects(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let options = hash_state(this).options;
    let right = hash_state(other).items.clone();
    hash_state(this)
        .items
        .clone()
        .into_iter()
        .any(|left| right.iter().any(|&candidate| same_by_options(options, left, candidate)))
}

extern "C" fn hash_is_subset(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return hash_state(this).items.is_empty();
    }
    let options = hash_state(this).options;
    let right = hash_state(other).items.clone();
    hash_state(this)
        .items
        .clone()
        .into_iter()
        .all(|left| right.iter().any(|&candidate| same_by_options(options, left, candidate)))
}

extern "C" fn hash_is_equal(this: Id, selector: Sel, other: Id) -> bool {
    other != 0 && hash_state(this).items.len() == hash_state(other).items.len() && hash_is_subset(this, selector, other)
}

extern "C" fn hash_union(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    for item in hash_state(other).items.clone() {
        hash_add(this, 0, item);
    }
}

extern "C" fn hash_minus(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    for item in hash_state(other).items.clone() {
        hash_remove(this, 0, item);
    }
}

extern "C" fn hash_intersect(this: Id, _: Sel, other: Id) {
    let right = if other == 0 {
        Vec::new()
    } else {
        hash_state(other).items.clone()
    };
    let options = hash_state(this).options;
    let remove: Vec<Id> = hash_state(this)
        .items
        .clone()
        .into_iter()
        .filter(|&left| !right.iter().any(|&candidate| same_by_options(options, left, candidate)))
        .collect();
    for item in remove {
        hash_remove(this, 0, item);
    }
}

extern "C" fn hash_fast_enum(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    fast_enumerate_slice(&hash_state(this).items, state, buffer, length)
}

extern "C" fn map_with_options(class: Class, _: Sel, key_options: usize, value_options: usize) -> Id {
    let object = runtime::alloc_instance(class);
    let state = map_state(object);
    state.key_options = key_options;
    state.value_options = value_options;
    object
}

extern "C" fn map_strong_to_strong(class: Class, selector: Sel) -> Id {
    map_with_options(class, selector, OPTION_STRONG_MEMORY, OPTION_STRONG_MEMORY)
}

extern "C" fn map_weak_to_strong(class: Class, selector: Sel) -> Id {
    map_with_options(class, selector, OPTION_WEAK_MEMORY, OPTION_STRONG_MEMORY)
}

extern "C" fn map_strong_to_weak(class: Class, selector: Sel) -> Id {
    map_with_options(class, selector, OPTION_STRONG_MEMORY, OPTION_WEAK_MEMORY)
}

extern "C" fn map_weak_to_weak(class: Class, selector: Sel) -> Id {
    map_with_options(class, selector, OPTION_WEAK_MEMORY, OPTION_WEAK_MEMORY)
}

extern "C" fn map_init(this: Id, _: Sel) -> Id {
    map_state(this);
    this
}

extern "C" fn map_init_options(this: Id, _: Sel, key_options: usize, value_options: usize, _capacity: usize) -> Id {
    let state = map_state(this);
    state.key_options = key_options;
    state.value_options = value_options;
    this
}

extern "C" fn map_count(this: Id, _: Sel) -> usize {
    map_state(this).pairs.len()
}

extern "C" fn map_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let key_options = map_state(this).key_options;
    let snapshot = map_state(this).pairs.clone();
    snapshot
        .into_iter()
        .find(|&(stored_key, _)| same_by_options(key_options, stored_key, key))
        .map_or(0, |(_, value)| value)
}

extern "C" fn map_set_object(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    if value == 0 {
        map_remove_key(this, 0, key);
        return;
    }
    let (key_options, value_options) = {
        let state = map_state(this);
        (state.key_options, state.value_options)
    };
    let existing = map_state(this)
        .pairs
        .clone()
        .into_iter()
        .position(|(stored_key, _)| same_by_options(key_options, stored_key, key));
    if is_strong(value_options) {
        counted::keep(value);
    }
    match existing {
        Some(index) => {
            let old = std::mem::replace(&mut map_state(this).pairs[index].1, value);
            if is_strong(value_options) {
                counted::game_release(old);
            }
        }
        None => {
            if is_strong(key_options) {
                counted::keep(key);
            }
            map_state(this).pairs.push((key, value));
        }
    }
}

extern "C" fn map_remove_key(this: Id, _: Sel, key: Id) {
    if key == 0 {
        return;
    }
    let (key_options, value_options) = {
        let state = map_state(this);
        (state.key_options, state.value_options)
    };
    let existing = map_state(this)
        .pairs
        .clone()
        .into_iter()
        .position(|(stored_key, _)| same_by_options(key_options, stored_key, key));
    if let Some(index) = existing {
        let (removed_key, removed_value) = map_state(this).pairs.remove(index);
        if is_strong(key_options) {
            counted::game_release(removed_key);
        }
        if is_strong(value_options) {
            counted::game_release(removed_value);
        }
    }
}

extern "C" fn map_remove_all(this: Id, _: Sel) {
    let state = map_state(this);
    let (strong_key, strong_value) = (is_strong(state.key_options), is_strong(state.value_options));
    let removed = std::mem::take(&mut state.pairs);
    for (removed_key, removed_value) in removed {
        if strong_key {
            counted::game_release(removed_key);
        }
        if strong_value {
            counted::game_release(removed_value);
        }
    }
}

extern "C" fn map_key_enumerator(this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = map_state(this).pairs.iter().map(|&(key, _)| key).collect();
    enumerator(keys)
}

extern "C" fn map_object_enumerator(this: Id, _: Sel) -> Id {
    let values: Vec<Id> = map_state(this).pairs.iter().map(|&(_, value)| value).collect();
    enumerator(values)
}

extern "C" fn map_dictionary_representation(this: Id, _: Sel) -> Id {
    dictionary_from(&map_state(this).pairs)
}

extern "C" fn map_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let (key_options, value_options, pairs) = {
        let state = map_state(this);
        (state.key_options, state.value_options, state.pairs.clone())
    };
    let copy = map_with_options(runtime::class_named("NSMapTable"), 0, key_options, value_options);
    for (key, value) in pairs {
        map_set_object(copy, 0, value, key);
    }
    copy
}

extern "C" fn map_fast_enum(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    let keys: Vec<Id> = map_state(this).pairs.iter().map(|&(key, _)| key).collect();
    fast_enumerate_slice(&keys, state, buffer, length)
}

fn fast_enumerate_slice(
    list: &[Id],
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    unsafe {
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

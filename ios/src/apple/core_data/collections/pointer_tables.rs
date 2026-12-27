//! Foundation `NSHashTable` and `NSMapTable` pointer/object collection stand-ins.
//!
//! Registered by `super::register` at startup so games referencing `NSHashTable` or `NSMapTable`
//! (with strong, zeroing-weak, or pointer-personality options) work safely without dangling pointers.
//!
//! Uses `super::{array, dictionary, enumerator, pointer_entries}` helpers, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `NSHashTable` handlers, and `NSMapTable` handlers.

use super::array::array_from;
use super::dictionary::dictionary_from;
use super::enumerator::enumerator;
use super::pointer_entries::{
    goes_by_pointer, mark_of, same_by_options, takes_nothing, Entry, HeldItem, OPTION_STRONG_MEMORY, OPTION_WEAK_MEMORY,
};
use super::{COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FAST_ENUMERATION_WORDS: usize = 8;

struct HashTableState {
    options: usize,
    items: Vec<Entry>,
}

struct MapTableState {
    key_options: usize,
    value_options: usize,
    pairs: Vec<(Entry, Entry)>,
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
            ("dealloc", hash_dealloc as usize),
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
            ("dealloc", map_dealloc as usize),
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

fn compact_hash(this: Id) -> Vec<HeldItem> {
    let state = hash_state(this);
    let mut alive = Vec::with_capacity(state.items.len());
    state.items.retain(|entry| match entry.load() {
        Some(held) => {
            alive.push(held);
            true
        }
        None => false,
    });
    alive
}

fn compact_map(this: Id) -> Vec<(HeldItem, HeldItem)> {
    let state = map_state(this);
    let mut alive = Vec::with_capacity(state.pairs.len());
    state.pairs.retain(|(key, value)| match (key.load(), value.load()) {
        (Some(held_key), Some(held_value)) => {
            alive.push((held_key, held_value));
            true
        }
        _ => false,
    });
    alive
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

fn free_boxed<T>(this: Id) {
    unsafe {
        let slot = (this + PAYLOAD_OFFSET) as *mut *mut T;
        if !(*slot).is_null() {
            let owned = Box::from_raw(*slot);
            *slot = std::ptr::null_mut();
            drop(owned);
        }
    }
}

/// Where a key is in a map table. Mostly it is the very same object, which is found without asking any.
fn map_place(this: Id, key: Id) -> Option<usize> {
    let state = map_state(this);
    if key == 0 && !takes_nothing(state.key_options) {
        return None;
    }
    let place = state.pairs.iter().position(|(stored_key, _)| *stored_key.slot == key);
    if let Some(place) = place {
        let (stored_key, value) = &state.pairs[place];
        if stored_key.is_alive() && value.is_alive() {
            return Some(place);
        }
        // Its value has gone, so there is no such entry any more.
        let gone = state.pairs.remove(place);
        drop(gone);
    }
    let options = state.key_options;
    if goes_by_pointer(options) {
        return None;
    }
    let mark = mark_of(options, key);
    let mut place = 0;
    // Looked at anew each time, as asking an object may run a game's code, which may change the table.
    while let Some((stored_key, value)) = map_state(this).pairs.get(place) {
        if stored_key.mark == mark && value.is_alive() {
            let (held, slot) = (stored_key.load(), stored_key.place());
            let same = held.is_some_and(|held| same_by_options(options, held.value, key));
            let now = map_state(this)
                .pairs
                .iter()
                .position(|(stored, _)| stored.place() == slot);
            match now {
                Some(now) if same => return Some(now),
                Some(now) => place = now,
                None => continue,
            }
        }
        place += 1;
    }
    None
}

/// Where an item is in a hash table, looked for in the same way.
fn hash_place(this: Id, item: Id) -> Option<usize> {
    let state = hash_state(this);
    let place = state.items.iter().position(|entry| *entry.slot == item);
    if place.is_some_and(|place| state.items[place].is_alive()) {
        return place;
    }
    let options = state.options;
    if goes_by_pointer(options) {
        return None;
    }
    let mark = mark_of(options, item);
    let mut place = 0;
    while let Some(entry) = hash_state(this).items.get(place) {
        if entry.mark == mark {
            let (held, slot) = (entry.load(), entry.place());
            let same = held.is_some_and(|held| same_by_options(options, held.value, item));
            let now = hash_state(this).items.iter().position(|entry| entry.place() == slot);
            match now {
                Some(now) if same => return Some(now),
                Some(now) => place = now,
                None => continue,
            }
        }
        place += 1;
    }
    None
}

extern "C" fn hash_dealloc(this: Id, _: Sel) {
    free_boxed::<HashTableState>(this);
}

extern "C" fn hash_count(this: Id, _: Sel) -> usize {
    let state = hash_state(this);
    state.items.retain(Entry::is_alive);
    state.items.len()
}

extern "C" fn hash_all_objects(this: Id, _: Sel) -> Id {
    let alive = compact_hash(this);
    let raw: Vec<Id> = alive.iter().map(|item| item.value).collect();
    array_from(&raw)
}

extern "C" fn hash_any_object(this: Id, _: Sel) -> Id {
    compact_hash(this).into_iter().next().map_or(0, HeldItem::into_return)
}

extern "C" fn hash_member(this: Id, _: Sel, item: Id) -> Id {
    if item == 0 {
        return 0;
    }
    let place = hash_place(this, item);
    let held = place.and_then(|place| hash_state(this).items.get(place)?.load());
    held.map_or(0, HeldItem::into_return)
}

extern "C" fn hash_contains(this: Id, _: Sel, item: Id) -> bool {
    item != 0 && hash_place(this, item).is_some()
}

extern "C" fn hash_add(this: Id, _: Sel, item: Id) {
    let options = hash_state(this).options;
    if (item != 0 || takes_nothing(options)) && hash_place(this, item).is_none() {
        let entry = Entry::key(options, item);
        let items = &mut hash_state(this).items;
        // Those whose object has gone are cleared away each time the list would have to grow.
        if items.len() == items.capacity() {
            items.retain(Entry::is_alive);
        }
        items.push(entry);
    }
}

extern "C" fn hash_remove(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    if let Some(place) = hash_place(this, item) {
        // Let go only once the table is done, as its end may run a game's code.
        let removed = hash_state(this).items.remove(place);
        drop(removed);
    }
}

extern "C" fn hash_remove_all(this: Id, _: Sel) {
    // Let go only once the table is empty, as their end may run a game's code.
    let removed = std::mem::take(&mut hash_state(this).items);
    drop(removed);
}

extern "C" fn hash_enumerator(this: Id, _: Sel) -> Id {
    let alive = compact_hash(this);
    let raw: Vec<Id> = alive.into_iter().map(HeldItem::into_return).collect();
    enumerator(raw)
}

extern "C" fn hash_set_representation(this: Id, _: Sel) -> Id {
    let alive = compact_hash(this);
    let raw: Vec<Id> = alive.iter().map(|item| item.value).collect();
    extras::set_from(&raw)
}

extern "C" fn hash_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let options = hash_state(this).options;
    let alive = compact_hash(this);
    let copy = hash_with_options(runtime::class_named("NSHashTable"), 0, options);
    for item in &alive {
        hash_add(copy, 0, item.value);
    }
    copy
}

fn holds_same(items: &[HeldItem], options: usize, wanted: &HeldItem) -> bool {
    items
        .iter()
        .any(|item| same_by_options(options, wanted.value, item.value))
}

extern "C" fn hash_intersects(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let options = hash_state(this).options;
    let left_items = compact_hash(this);
    let right_items = compact_hash(other);
    left_items.iter().any(|left| holds_same(&right_items, options, left))
}

extern "C" fn hash_is_subset(this: Id, _: Sel, other: Id) -> bool {
    let left_items = compact_hash(this);
    if other == 0 {
        return left_items.is_empty();
    }
    let options = hash_state(this).options;
    let right_items = compact_hash(other);
    left_items.iter().all(|left| holds_same(&right_items, options, left))
}

extern "C" fn hash_is_equal(this: Id, selector: Sel, other: Id) -> bool {
    other != 0 && hash_count(this, selector) == hash_count(other, selector) && hash_is_subset(this, selector, other)
}

extern "C" fn hash_union(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    for item in &compact_hash(other) {
        hash_add(this, 0, item.value);
    }
}

extern "C" fn hash_minus(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    for item in &compact_hash(other) {
        hash_remove(this, 0, item.value);
    }
}

extern "C" fn hash_intersect(this: Id, _: Sel, other: Id) {
    let right_items = if other == 0 { Vec::new() } else { compact_hash(other) };
    let options = hash_state(this).options;
    let remove: Vec<HeldItem> = compact_hash(this)
        .into_iter()
        .filter(|left| !holds_same(&right_items, options, left))
        .collect();
    for item in &remove {
        hash_remove(this, 0, item.value);
    }
}

extern "C" fn hash_fast_enum(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    let alive: Vec<Id> = compact_hash(this).into_iter().map(HeldItem::into_return).collect();
    fast_enumerate_slice(&alive, state, buffer, length)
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

extern "C" fn map_dealloc(this: Id, _: Sel) {
    free_boxed::<MapTableState>(this);
}

extern "C" fn map_count(this: Id, _: Sel) -> usize {
    let state = map_state(this);
    state.pairs.retain(|(key, value)| key.is_alive() && value.is_alive());
    state.pairs.len()
}

extern "C" fn map_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    let place = map_place(this, key);
    let held = place.and_then(|place| map_state(this).pairs.get(place)?.1.load());
    held.map_or(0, HeldItem::into_return)
}

extern "C" fn map_set_object(this: Id, _: Sel, value: Id, key: Id) {
    let (key_options, value_options) = {
        let state = map_state(this);
        (state.key_options, state.value_options)
    };
    if key == 0 && !takes_nothing(key_options) {
        return;
    }
    if value == 0 && !takes_nothing(value_options) {
        map_remove_key(this, 0, key);
        return;
    }
    let place = map_place(this, key);
    let replacement = Entry::new(value_options, value);
    if let Some(pair) = place.and_then(|place| map_state(this).pairs.get_mut(place)) {
        let old = std::mem::replace(&mut pair.1, replacement);
        drop(old);
        return;
    }
    let entry = Entry::key(key_options, key);
    let pairs = &mut map_state(this).pairs;
    if pairs.len() == pairs.capacity() {
        pairs.retain(|(key, value)| key.is_alive() && value.is_alive());
    }
    pairs.push((entry, replacement));
}

extern "C" fn map_remove_key(this: Id, _: Sel, key: Id) {
    if let Some(place) = map_place(this, key) {
        let removed = map_state(this).pairs.remove(place);
        drop(removed);
    }
}

extern "C" fn map_remove_all(this: Id, _: Sel) {
    let removed = std::mem::take(&mut map_state(this).pairs);
    drop(removed);
}

extern "C" fn map_key_enumerator(this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = compact_map(this)
        .into_iter()
        .map(|(key, _)| key.into_return())
        .collect();
    enumerator(keys)
}

extern "C" fn map_object_enumerator(this: Id, _: Sel) -> Id {
    let values: Vec<Id> = compact_map(this)
        .into_iter()
        .map(|(_, value)| value.into_return())
        .collect();
    enumerator(values)
}

extern "C" fn map_dictionary_representation(this: Id, _: Sel) -> Id {
    let alive = compact_map(this);
    let raw: Vec<(Id, Id)> = alive.iter().map(|(key, value)| (key.value, value.value)).collect();
    dictionary_from(&raw)
}

extern "C" fn map_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let (key_options, value_options) = {
        let state = map_state(this);
        (state.key_options, state.value_options)
    };
    let alive = compact_map(this);
    let copy = map_with_options(runtime::class_named("NSMapTable"), 0, key_options, value_options);
    for (key, value) in &alive {
        map_set_object(copy, 0, value.value, key.value);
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
    let keys: Vec<Id> = compact_map(this)
        .into_iter()
        .map(|(key, _)| key.into_return())
        .collect();
    fast_enumerate_slice(&keys, state, buffer, length)
}

/// A map table's keys and values, as the C functions walk through them.
pub fn map_pairs(this: Id) -> Vec<(Id, Id)> {
    let alive = compact_map(this).into_iter();
    alive
        .map(|(key, value)| (key.into_return(), value.into_return()))
        .collect()
}

/// A hash table's items, for the same.
pub fn hash_items(this: Id) -> Vec<Id> {
    compact_hash(this).into_iter().map(HeldItem::into_return).collect()
}

/// Hands the next part of `list` to a `for ... in` loop (`countByEnumeratingWithState:...`).
pub fn fast_enumerate_slice(
    list: &[Id],
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    let start = unsafe { (*state)[0] };
    let rest = list.get(start..).unwrap_or_default();
    hand_out(&rest[..rest.len().min(length.max(1))], state, buffer)
}

/// Hands exactly these to a `for ... in` loop; there must be room for them in `buffer`.
pub fn hand_out(part: &[Id], state: *mut [usize; FAST_ENUMERATION_WORDS], buffer: *mut Id) -> usize {
    unsafe {
        for (index, &item) in part.iter().enumerate() {
            *buffer.add(index) = item;
        }
        // Also for an empty list: .NET reads the change counter before it looks at the count.
        (*state)[0] += part.len();
        (*state)[1] = buffer as usize;
        (*state)[2] = (&(*state)[3]) as *const usize as usize;
    }
    part.len()
}

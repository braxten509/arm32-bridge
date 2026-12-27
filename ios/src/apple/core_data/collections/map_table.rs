//! Foundation `NSMapTable` pointer/object key-value collection stand-in.
//!
//! Registered by `super::pointer_tables::register` at startup so games referencing `NSMapTable`
//! (with strong, zeroing-weak, or pointer-personality options) work safely without dangling pointers.
//!
//! Uses `super::{dictionary, pointer_entries, pointer_tables}`,
//! `crate::apple::shared::{counted, object, sweeper}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `MapTableState`, `register`, lookup/compaction helpers, Objective-C
//! method handlers, and `map_pairs`.

use super::dictionary::dictionary_from;
use super::enumerator::enumerator_for;
use super::pointer_entries::{
    goes_by_pointer, holds_objects, mark_of, same_by_options, takes_nothing, BucketIndex, Entry, HeldItem,
    OPTION_STRONG_MEMORY, OPTION_WEAK_MEMORY,
};
use super::pointer_tables::{fast_enumerate_slice_tracked, free_boxed, FAST_ENUMERATION_WORDS, MOST_PROBES};
use super::{COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

struct MapTableState {
    key_options: usize,
    value_options: usize,
    pairs: Vec<(Entry, Entry)>,
    index: BucketIndex,
    mutations: usize,
}

/// Registers `NSMapTable` class and Objective-C methods.
pub(super) fn register() {
    let map_table = define_class("NSMapTable", "NSObject", COLLECTION_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(map_table, free_boxed::<MapTableState>);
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

fn map_state(object: Id) -> &'static mut MapTableState {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut MapTableState;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(MapTableState {
                key_options: OPTION_STRONG_MEMORY,
                value_options: OPTION_STRONG_MEMORY,
                pairs: Vec::new(),
                index: BucketIndex::default(),
                mutations: 0,
            }));
        }
        &mut **slot
    }
}

/// The pairs still there, held; those whose key or value has gone leave the table.
fn compact_map(this: Id) -> Vec<(HeldItem, HeldItem)> {
    let state = map_state(this);
    let loaded: Vec<Option<(HeldItem, HeldItem)>> = state
        .pairs
        .iter()
        .map(|(key, value)| Some((key.load()?, value.load()?)))
        .collect();
    if loaded.iter().any(Option::is_none) {
        let mut stays = loaded.iter().map(Option::is_some);
        let (kept, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pairs)
            .into_iter()
            .partition(|_| stays.next() == Some(true));
        state.pairs = kept;
        let pairs = &state.pairs;
        state.index.rebuild(pairs.len(), |place| pairs[place].0.mark);
        // Last, with table and index in order: letting go may run code that uses the table.
        drop(gone);
    }
    loaded.into_iter().flatten().collect()
}

fn map_swap_remove(state: &mut MapTableState, place: usize) -> (Entry, Entry) {
    let last = state.pairs.len() - 1;
    let removed_mark = state.pairs[place].0.mark;
    let moved_mark = state.pairs[last].0.mark;
    let pairs = &state.pairs;
    state
        .index
        .on_swap_remove(place, last, removed_mark, moved_mark, |entry_index| {
            pairs[entry_index].0.mark
        });
    state.pairs.swap_remove(place)
}

/// Where a key is in a map table, probing the hash index when bucketed.
fn map_place(this: Id, key: Id) -> Option<usize> {
    let options = map_state(this).key_options;
    if key == 0 && !takes_nothing(options) {
        return None;
    }
    if map_state(this).pairs.is_empty() {
        return None;
    }
    if !map_state(this).index.is_bucketed() {
        let state = map_state(this);
        if let Some(place) = state.pairs.iter().position(|(stored_key, _)| *stored_key.slot == key) {
            let (stored_key, value) = &state.pairs[place];
            if stored_key.is_alive() && value.is_alive() {
                return Some(place);
            }
            let gone = map_swap_remove(state, place);
            drop(gone);
        }
        if goes_by_pointer(options) {
            return None;
        }
        let mark = mark_of(options, key);
        let mut place = 0;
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
        return None;
    }

    let mark = mark_of(options, key);
    for _ in 0..MOST_PROBES {
        let state = map_state(this);
        if !state.index.is_bucketed() {
            return map_place(this, key);
        }
        let version = state.index.version();
        let mut bucket = state.index.home(mark);
        loop {
            let place = map_state(this).index.slot(bucket)?;
            let (entry_mark, same_pointer, alive_key, alive_value, held) = {
                let (stored_key, value) = &map_state(this).pairs[place];
                if stored_key.mark != mark {
                    (stored_key.mark, false, false, false, None)
                } else {
                    let same_pointer = *stored_key.slot == key;
                    let held = stored_key.load();
                    let alive_value = value.is_alive();
                    (stored_key.mark, same_pointer, held.is_some(), alive_value, held)
                }
            };
            if entry_mark == mark {
                if same_pointer {
                    if alive_key && alive_value {
                        return Some(place);
                    }
                    let gone = map_swap_remove(map_state(this), place);
                    drop(gone);
                    break;
                }
                if !goes_by_pointer(options) && alive_key && alive_value {
                    let same = held.is_some_and(|held| same_by_options(options, held.value, key));
                    if map_state(this).index.version() != version {
                        break;
                    }
                    if same {
                        return Some(place);
                    }
                }
            }
            bucket = map_state(this).index.after(bucket);
        }
    }
    None
}

/// An empty table that the caller holds.
fn new_map(class: Class, key_options: usize, value_options: usize) -> Id {
    let object = runtime::alloc_instance(class);
    let state = map_state(object);
    state.key_options = key_options;
    state.value_options = value_options;
    object
}

extern "C" fn map_with_options(class: Class, _: Sel, key_options: usize, value_options: usize) -> Id {
    counted::autorelease(new_map(class, key_options, value_options))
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
    compact_map(this).len()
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
    // Those that have gone are cleared away each time the list would have to grow, before the key is
    // looked for: letting go of them may change the table.
    let pairs = &map_state(this).pairs;
    if pairs.len() == pairs.capacity() {
        drop(compact_map(this));
    }
    let place = map_place(this, key);
    let replacement = Entry::new(value_options, value);
    if let Some(pair) = place.and_then(|place| map_state(this).pairs.get_mut(place)) {
        let old = std::mem::replace(&mut pair.1, replacement);
        let state = map_state(this);
        state.mutations = state.mutations.wrapping_add(1);
        drop(old);
        return;
    }
    let entry = Entry::key(key_options, key);
    let mark = entry.mark;
    let state = map_state(this);
    state.pairs.push((entry, replacement));
    state.mutations = state.mutations.wrapping_add(1);
    let pairs = &state.pairs;
    state.index.on_push(pairs.len(), mark, |place| pairs[place].0.mark);
}

extern "C" fn map_remove_key(this: Id, _: Sel, key: Id) {
    if let Some(place) = map_place(this, key) {
        let state = map_state(this);
        let removed = map_swap_remove(state, place);
        state.mutations = state.mutations.wrapping_add(1);
        drop(removed);
    }
}

extern "C" fn map_remove_all(this: Id, _: Sel) {
    let state = map_state(this);
    state.index.clear();
    let removed = std::mem::take(&mut state.pairs);
    if !removed.is_empty() {
        state.mutations = state.mutations.wrapping_add(1);
    }
    drop(removed);
}

fn map_mutations_address(this: Id) -> usize {
    &map_state(this).mutations as *const usize as usize
}

fn map_next_key(this: Id, cursor: &mut usize) -> Option<Id> {
    let state = map_state(this);
    while *cursor < state.pairs.len() {
        let pair = &state.pairs[*cursor];
        *cursor += 1;
        if let (Some(key), Some(_value)) = (pair.0.load(), pair.1.load()) {
            return Some(key.into_return());
        }
    }
    None
}

fn map_next_value(this: Id, cursor: &mut usize) -> Option<Id> {
    let state = map_state(this);
    while *cursor < state.pairs.len() {
        let pair = &state.pairs[*cursor];
        *cursor += 1;
        if let (Some(_key), Some(value)) = (pair.0.load(), pair.1.load()) {
            return Some(value.into_return());
        }
    }
    None
}

extern "C" fn map_key_enumerator(this: Id, _: Sel) -> Id {
    let raw = !holds_objects(map_state(this).key_options);
    enumerator_for(this, 0, map_next_key, map_mutations_address, raw)
}

extern "C" fn map_object_enumerator(this: Id, _: Sel) -> Id {
    let raw = !holds_objects(map_state(this).value_options);
    enumerator_for(this, 0, map_next_value, map_mutations_address, raw)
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
    let copy = new_map(runtime::class_named("NSMapTable"), key_options, value_options);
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
    fast_enumerate_slice_tracked(&keys, state, buffer, length, map_mutations_address(this))
}

/// A map table's keys and values, as the C functions walk through them.
pub fn map_pairs(this: Id) -> Vec<(Id, Id)> {
    let alive = compact_map(this).into_iter();
    alive
        .map(|(key, value)| (key.into_return(), value.into_return()))
        .collect()
}

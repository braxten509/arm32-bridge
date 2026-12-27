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
use super::enumerator::enumerator_for;
pub use super::map_table::map_pairs;
use super::pointer_entries::{
    goes_by_pointer, holds_objects, mark_of, same_by_options, takes_nothing, BucketIndex, Entry, HeldItem,
    OPTION_STRONG_MEMORY, OPTION_WEAK_MEMORY,
};
use super::{COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const FAST_ENUMERATION_WORDS: usize = 8;
pub(super) const MOST_PROBES: usize = 8;

struct HashTableState {
    options: usize,
    items: Vec<Entry>,
    index: BucketIndex,
    mutations: usize,
}

/// Registers `NSHashTable` and `NSMapTable` classes and Objective-C methods.
pub(super) fn register() {
    let hash_table = define_class("NSHashTable", "NSObject", COLLECTION_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(hash_table, free_boxed::<HashTableState>);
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
    super::map_table::register();
}

fn hash_state(object: Id) -> &'static mut HashTableState {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut HashTableState;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(HashTableState {
                options: OPTION_STRONG_MEMORY,
                items: Vec::new(),
                index: BucketIndex::default(),
                mutations: 0,
            }));
        }
        &mut **slot
    }
}

fn compact_hash(this: Id) -> Vec<HeldItem> {
    let state = hash_state(this);
    let before = state.items.len();
    let mut alive = Vec::with_capacity(before);
    state.items.retain(|entry| match entry.load() {
        Some(held) => {
            alive.push(held);
            true
        }
        None => false,
    });
    if state.items.len() != before {
        let items = &state.items;
        state.index.rebuild(items.len(), |place| items[place].mark);
    }
    alive
}

fn hash_swap_remove(state: &mut HashTableState, place: usize) -> Entry {
    let last = state.items.len() - 1;
    let removed_mark = state.items[place].mark;
    let moved_mark = state.items[last].mark;
    let items = &state.items;
    state
        .index
        .on_swap_remove(place, last, removed_mark, moved_mark, |entry_index| {
            items[entry_index].mark
        });
    state.items.swap_remove(place)
}

/// An empty table that the caller holds.
fn new_hash(class: Class, options: usize) -> Id {
    let object = runtime::alloc_instance(class);
    hash_state(object).options = options;
    object
}

extern "C" fn hash_with_options(class: Class, _: Sel, options: usize) -> Id {
    counted::autorelease(new_hash(class, options))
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

fn hash_mutations_address(this: Id) -> usize {
    &hash_state(this).mutations as *const usize as usize
}

fn hash_next_item(this: Id, cursor: &mut usize) -> Option<Id> {
    let state = hash_state(this);
    while *cursor < state.items.len() {
        let held = state.items[*cursor].load();
        *cursor += 1;
        if let Some(held) = held {
            return Some(held.into_return());
        }
    }
    None
}

pub(super) fn free_boxed<T>(this: Id) {
    unsafe {
        let slot = (this + PAYLOAD_OFFSET) as *mut *mut T;
        if !(*slot).is_null() {
            let owned = Box::from_raw(*slot);
            *slot = std::ptr::null_mut();
            drop(owned);
        }
    }
}

/// Where an item is in a hash table, probing the hash index when bucketed.
fn hash_place(this: Id, item: Id) -> Option<usize> {
    let options = hash_state(this).options;
    if hash_state(this).items.is_empty() {
        return None;
    }
    if !hash_state(this).index.is_bucketed() {
        let state = hash_state(this);
        let place = state.items.iter().position(|entry| *entry.slot == item);
        if place.is_some_and(|place| state.items[place].is_alive()) {
            return place;
        }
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
        return None;
    }

    let mark = mark_of(options, item);
    for _ in 0..MOST_PROBES {
        let state = hash_state(this);
        if !state.index.is_bucketed() {
            return hash_place(this, item);
        }
        let version = state.index.version();
        let mut bucket = state.index.home(mark);
        loop {
            let place = hash_state(this).index.slot(bucket)?;
            let (entry_mark, same_pointer, held) = {
                let entry = &hash_state(this).items[place];
                if entry.mark != mark {
                    (entry.mark, false, None)
                } else {
                    (entry.mark, *entry.slot == item, entry.load())
                }
            };
            if entry_mark == mark {
                if same_pointer && held.is_some() {
                    return Some(place);
                }
                if !goes_by_pointer(options) && held.is_some() {
                    let same = held.is_some_and(|held| same_by_options(options, held.value, item));
                    if hash_state(this).index.version() != version {
                        break;
                    }
                    if same {
                        return Some(place);
                    }
                }
            }
            bucket = hash_state(this).index.after(bucket);
        }
    }
    None
}

extern "C" fn hash_dealloc(this: Id, _: Sel) {
    free_boxed::<HashTableState>(this);
}

extern "C" fn hash_count(this: Id, _: Sel) -> usize {
    let state = hash_state(this);
    let before = state.items.len();
    state.items.retain(Entry::is_alive);
    if state.items.len() != before {
        let items = &state.items;
        state.index.rebuild(items.len(), |place| items[place].mark);
    }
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
        let mark = entry.mark;
        let state = hash_state(this);
        // Those whose object has gone are cleared away each time the list would have to grow.
        if state.items.len() == state.items.capacity() {
            let before = state.items.len();
            state.items.retain(Entry::is_alive);
            if state.items.len() != before {
                let items = &state.items;
                state.index.rebuild(items.len(), |place| items[place].mark);
            }
        }
        state.items.push(entry);
        state.mutations = state.mutations.wrapping_add(1);
        let items = &state.items;
        state.index.on_push(items.len(), mark, |place| items[place].mark);
    }
}

extern "C" fn hash_remove(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    if let Some(place) = hash_place(this, item) {
        // Let go only once the table is done, as its end may run a game's code.
        let state = hash_state(this);
        let removed = hash_swap_remove(state, place);
        state.mutations = state.mutations.wrapping_add(1);
        drop(removed);
    }
}

extern "C" fn hash_remove_all(this: Id, _: Sel) {
    // Let go only once the table is empty, as their end may run a game's code.
    let state = hash_state(this);
    state.index.clear();
    let removed = std::mem::take(&mut state.items);
    if !removed.is_empty() {
        state.mutations = state.mutations.wrapping_add(1);
    }
    drop(removed);
}

extern "C" fn hash_enumerator(this: Id, _: Sel) -> Id {
    let raw = !holds_objects(hash_state(this).options);
    enumerator_for(this, 0, hash_next_item, hash_mutations_address, raw)
}

extern "C" fn hash_set_representation(this: Id, _: Sel) -> Id {
    let alive = compact_hash(this);
    let raw: Vec<Id> = alive.iter().map(|item| item.value).collect();
    extras::set_autoreleased(&raw)
}

extern "C" fn hash_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let options = hash_state(this).options;
    let alive = compact_hash(this);
    let copy = new_hash(runtime::class_named("NSHashTable"), options);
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
    fast_enumerate_slice_tracked(&alive, state, buffer, length, hash_mutations_address(this))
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
    fast_enumerate_slice_tracked(list, state, buffer, length, 0)
}

/// Like [`fast_enumerate_slice`], watching `mutations` when non-zero.
pub fn fast_enumerate_slice_tracked(
    list: &[Id],
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
    mutations: usize,
) -> usize {
    let start = unsafe { (*state)[0] };
    let rest = list.get(start..).unwrap_or_default();
    hand_out_tracked(&rest[..rest.len().min(length)], state, buffer, mutations)
}

/// Hands exactly these to a `for ... in` loop; there must be room for them in `buffer`.
pub fn hand_out(part: &[Id], state: *mut [usize; FAST_ENUMERATION_WORDS], buffer: *mut Id) -> usize {
    hand_out_tracked(part, state, buffer, 0)
}

/// Like [`hand_out`], pointing `mutationsPtr` at `mutations` when non-zero.
pub fn hand_out_tracked(
    part: &[Id],
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    mutations: usize,
) -> usize {
    unsafe {
        for (index, &item) in part.iter().enumerate() {
            *buffer.add(index) = item;
        }
        // Also for an empty list: .NET reads the change counter before it looks at the count.
        (*state)[0] += part.len();
        (*state)[1] = buffer as usize;
        (*state)[2] = if mutations != 0 {
            mutations
        } else {
            (&(*state)[3]) as *const usize as usize
        };
    }
    part.len()
}

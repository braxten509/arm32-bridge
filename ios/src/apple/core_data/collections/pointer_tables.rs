//! Foundation `NSHashTable` and `NSMapTable` pointer/object collection stand-ins.
//!
//! Registered by `super::register` at startup so games referencing `NSHashTable` or `NSMapTable`
//! (with strong, zeroing-weak, or pointer-personality options) work safely without dangling pointers.
//!
//! Uses `super::{array, dictionary, enumerator}` helpers, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `NSPointerFunctions` option constants, zeroing `Entry` storage types,
//! `register`, `NSHashTable` handlers, and `NSMapTable` handlers.

use super::array::array_from;
use super::dictionary::dictionary_from;
use super::enumerator::enumerator;
use super::{keys_equal, COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OPTION_STRONG_MEMORY: usize = 0;
const OPTION_ZEROING_WEAK_MEMORY: usize = 1;
const OPTION_WEAK_MEMORY: usize = 5;
/// How entries are compared (`NSPointerFunctionsOptions`, the byte above the memory kind).
const PERSONALITY_MASK: usize = 0xFF00;
const PERSONALITY_OBJECT: usize = 0;
/// The entries are C strings.
const PERSONALITY_TEXT: usize = 3 << 8;
const OPTION_COPY_IN: usize = 1 << 16;
const MEMORY_MASK: usize = 0xFF;
const FAST_ENUMERATION_WORDS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageMode {
    Strong,
    Weak,
    Unretained,
}

/// Pinned heap slot so zeroing weak references stay registered at a stable address.
pub(super) struct Entry {
    slot: Box<Id>,
    mode: StorageMode,
}

impl Entry {
    pub(super) fn new(options: usize, item: Id) -> Self {
        let mode = mode_for(options);
        let mut slot = Box::new(0usize);
        match mode {
            StorageMode::Strong => {
                let stored = if options & OPTION_COPY_IN != 0 && item != 0 && runtime::responds(item, "copy") {
                    runtime::send(item, "copy", &[])
                } else {
                    if item != 0 {
                        counted::keep(item);
                    }
                    item
                };
                *slot = stored;
            }
            StorageMode::Weak => {
                counted::store_weak(slot.as_mut() as *mut Id, item);
            }
            StorageMode::Unretained => {
                *slot = item;
            }
        }
        Self { slot, mode }
    }

    fn load(&self) -> Option<HeldItem> {
        match self.mode {
            StorageMode::Weak => {
                let value = counted::load_weak_retained(self.slot.as_ref() as *const Id);
                (value != 0).then_some(HeldItem { value, retained: true })
            }
            StorageMode::Strong | StorageMode::Unretained => {
                let value = *self.slot;
                (value != 0).then_some(HeldItem { value, retained: false })
            }
        }
    }

    /// The pointer held now: 0 for NULL or a weak object that has gone.
    pub(super) fn read(&self) -> Id {
        self.load().map_or(0, HeldItem::into_return)
    }

    fn is_alive(&self) -> bool {
        self.load().is_some()
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        match self.mode {
            StorageMode::Weak => {
                counted::store_weak(self.slot.as_mut() as *mut Id, 0);
            }
            StorageMode::Strong => {
                let value = *self.slot;
                *self.slot = 0;
                if value != 0 {
                    counted::release(value);
                }
            }
            StorageMode::Unretained => {}
        }
    }
}

/// Temporary reference keeping a loaded weak object alive across equality checks or return.
struct HeldItem {
    value: Id,
    retained: bool,
}

impl HeldItem {
    fn into_return(mut self) -> Id {
        let value = self.value;
        if self.retained {
            self.retained = false;
            counted::autorelease(value)
        } else {
            value
        }
    }
}

impl Drop for HeldItem {
    fn drop(&mut self) {
        if self.retained && self.value != 0 {
            counted::release(self.value);
        }
    }
}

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

fn mode_for(options: usize) -> StorageMode {
    match options & MEMORY_MASK {
        OPTION_STRONG_MEMORY => StorageMode::Strong,
        OPTION_WEAK_MEMORY | OPTION_ZEROING_WEAK_MEMORY => StorageMode::Weak,
        _ => StorageMode::Unretained,
    }
}

/// Whether two entries count as the same. Only objects are asked with `-isEqual:`: plain
/// addresses, numbers and object pointers are the same only when their values are.
fn same_by_options(options: usize, left: Id, right: Id) -> bool {
    match options & PERSONALITY_MASK {
        PERSONALITY_OBJECT => keys_equal(left, right),
        PERSONALITY_TEXT => {
            left == right
                || left != 0
                    && right != 0
                    && unsafe { libc::strcmp(left as *const libc::c_char, right as *const libc::c_char) } == 0
        }
        _ => left == right,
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

/// Whether only the very same pointer counts as the same entry.
fn goes_by_pointer(options: usize) -> bool {
    !matches!(options & PERSONALITY_MASK, PERSONALITY_OBJECT | PERSONALITY_TEXT)
}

/// Where a key is in a map table. Mostly it is the very same object, which is found without asking any.
fn map_place(this: Id, key: Id) -> Option<usize> {
    let state = map_state(this);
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
    let alive = compact_map(this);
    let found = alive
        .iter()
        .find(|(stored_key, _)| same_by_options(options, stored_key.value, key))?;
    let pairs = &map_state(this).pairs;
    pairs
        .iter()
        .position(|(stored_key, _)| *stored_key.slot == found.0.value)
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
    let alive = compact_hash(this);
    let found = alive.iter().find(|held| same_by_options(options, held.value, item))?;
    let items = &hash_state(this).items;
    items.iter().position(|entry| *entry.slot == found.value)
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
    if item != 0 && hash_place(this, item).is_none() {
        let options = hash_state(this).options;
        hash_state(this).items.push(Entry::new(options, item));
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
    hash_state(this).items.clear();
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
    if key == 0 {
        return 0;
    }
    let place = map_place(this, key);
    let held = place.and_then(|place| map_state(this).pairs.get(place)?.1.load());
    held.map_or(0, HeldItem::into_return)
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
    let place = map_place(this, key);
    let replacement = Entry::new(value_options, value);
    if let Some(pair) = place.and_then(|place| map_state(this).pairs.get_mut(place)) {
        let old = std::mem::replace(&mut pair.1, replacement);
        drop(old);
        return;
    }
    map_state(this).pairs.push((Entry::new(key_options, key), replacement));
}

extern "C" fn map_remove_key(this: Id, _: Sel, key: Id) {
    if key == 0 {
        return;
    }
    if let Some(place) = map_place(this, key) {
        let removed = map_state(this).pairs.remove(place);
        drop(removed);
    }
}

extern "C" fn map_remove_all(this: Id, _: Sel) {
    map_state(this).pairs.clear();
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
        if !part.is_empty() {
            (*state)[0] += part.len();
            (*state)[1] = buffer as usize;
            (*state)[2] = (&(*state)[3]) as *const usize as usize;
        }
    }
    part.len()
}

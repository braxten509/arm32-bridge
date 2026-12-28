//! Core `NSDictionary` and `NSMutableDictionary` storage, lookup, mutation, and fast enumeration.
//!
//! Used by `super::register`, `super::{cache, dictionary_operations, enumerator}`, and callers
//! across Apple frameworks (via `dictionary_from`, `dictionary_get`, `dictionary_pairs`, and
//! `is_dictionary`). Foreign class-cluster subclasses are accessed through their primitive methods.
//!
//! Uses `super::{array, table}` helpers, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::libc::variadic`.
//!
//! Main parts, in order: primitive selector and variadic trampolines, public dictionary helpers,
//! sibling helpers and `register_methods`, and core `NSDictionary`/`NSMutableDictionary` methods.

use std::sync::{Once, OnceLock};

use super::array::{array_from, array_items};
use super::number::is_plain_number;
use super::subclasses::make_with_initializer;
use super::table::{find, find_with_mark, table_in, Table};
use super::{
    answers, classes, hand_out_tracked, isa, keep_all, keeps_our_storage, let_go_all, nil_terminated, raise_named,
    PrimitiveSelector, COUNT_SELECTOR, PAYLOAD_OFFSET,
};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// The initializer every way of filling a dictionary can go through.
pub(super) const INITIALIZER: &str = "initWithObjects:forKeys:count:";

static OBJECT_FOR_KEY_SELECTOR: PrimitiveSelector = PrimitiveSelector("objectForKey:", OnceLock::new());

// Apple arm64 passes every variadic argument in 8-byte stack slots.
crate::apple_system::libc::variadic!(ios_dict_with_objects_and_keys, 3, ios_dict_with_objects_and_keys_impl);
crate::apple_system::libc::variadic!(
    ios_dict_init_with_objects_and_keys,
    3,
    ios_dict_init_with_objects_and_keys_impl
);

/// A new `NSDictionary` of pairs that may have equal keys: then the first one counts.
pub fn dictionary_of_first(list: &[(Id, Id)]) -> Id {
    let object = runtime::alloc_instance(classes().dictionary);
    list.iter().for_each(|&(key, value)| add_pair(object, value, key));
    object
}

/// Creates a new immutable `NSDictionary` holding and retaining every `(key, value)` pair, whose keys all differ.
pub fn dictionary_from(list: &[(Id, Id)]) -> Id {
    let object = runtime::alloc_instance(classes().dictionary);
    list.iter().for_each(|&(key, value)| keep_all(&[key, value]));
    fill(object, list.to_vec());
    object
}

/// Reports whether `object` is an instance of `NSDictionary` or any subclass.
pub fn is_dictionary(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let class = isa(object);
    let ours = classes();
    if class == ours.dictionary || class == ours.mutable_dictionary {
        return true;
    }
    let runtime_state = lock();
    runtime_state.is_subclass(class, ours.dictionary)
}

/// Looks up `key` in any dictionary; one with storage of its own (Swift's are) is asked.
pub fn dictionary_get(object: Id, key: Id) -> Id {
    if object != 0 && !our_table(object) {
        return runtime::send(object, "objectForKey:", &[key]);
    }
    stored_value(object, key)
}

/// Looks up a key given as text, for which a string is made and given up again.
pub fn dictionary_named(object: Id, name: &str) -> Id {
    let key = string::make(name);
    let value = dictionary_get(object, key);
    counted::release(key);
    value
}

/// Looks up `key` in our own storage, without a message.
fn stored_value(object: Id, key: Id) -> Id {
    if object == 0 {
        return 0;
    }
    let place = find(shown(object), key);
    let entry = place.and_then(|place| shown(object).get(place));
    entry.map_or(0, |&(_, value)| value)
}

/// Returns a dictionary's entries in Apple `CFBasicHash` enumeration order (or via primitives).
pub fn dictionary_pairs(object: Id) -> Vec<(Id, Id)> {
    if object == 0 {
        return Vec::new();
    }
    if !our_table(object) && answers(object, "keyEnumerator") {
        let keys = runtime::send(object, "keyEnumerator", &[]);
        return std::iter::from_fn(|| Some(runtime::send(keys, "nextObject", &[])).filter(|&key| key != 0))
            .map(|key| (key, runtime::send(object, "objectForKey:", &[key])))
            .collect();
    }
    shown(object).in_order()
}

/// A dictionary's own table, to change it.
pub(super) fn pairs(object: Id) -> &'static mut Table<(Id, Id)> {
    // SAFETY: the word is ours, and the table lives as long as the dictionary.
    unsafe { &mut *table_in(object + PAYLOAD_OFFSET) }
}

/// The same for reading, which several threads may do at once.
pub(super) fn shown(object: Id) -> &'static Table<(Id, Id)> {
    // SAFETY: as above.
    unsafe { &*table_in(object + PAYLOAD_OFFSET) }
}

/// Gives a dictionary its entries, whose keys all differ. They are kept already.
pub(super) fn fill(object: Id, entries: Vec<(Id, Id)>) {
    let table = Table::of(entries);
    *pairs(object) = table;
}

/// Stores a `(key, value)` pair without copying the key (also used by `NSCache`).
pub(super) fn store_pair(this: Id, value: Id, key: Id) {
    keep_all(&[key, value]);
    loop {
        let (place, mark) = find_with_mark(shown(this), key);
        if let Some(entry) = place.and_then(|place| pairs(this).get_mut(place)) {
            // Release the replaced value and unused incoming key (the stored key stays).
            let old = std::mem::replace(&mut entry.1, value);
            pairs(this).note_mutation();
            let_go_all(&[old, key]);
            return;
        }
        if Table::push_with_mark(pairs(this), (key, value), mark) {
            return;
        }
    }
}

/// Stores a pair of a dictionary that is being made; of two equal keys the first one stays, like Apple's.
fn add_pair(this: Id, value: Id, key: Id) {
    keep_all(&[key, value]);
    loop {
        let (place, mark) = find_with_mark(shown(this), key);
        if place.is_some() {
            return let_go_all(&[key, value]);
        }
        if Table::push_with_mark(pairs(this), (key, value), mark) {
            return;
        }
    }
}

fn clean_up_dictionary(object: Id) {
    let pointer = unsafe {
        std::mem::replace(
            &mut *((object + PAYLOAD_OFFSET) as *mut *mut Table<(Id, Id)>),
            std::ptr::null_mut(),
        )
    };
    if !pointer.is_null() {
        let table = unsafe { Box::from_raw(pointer) };
        for &(removed_key, removed_value) in table.iter() {
            let_go_all(&[removed_key, removed_value]);
        }
    }
}

pub(super) fn register_methods(dictionary: Class, mutable_dictionary: Class) {
    sweeper::sweep_releasing_class(dictionary, clean_up_dictionary);
    sweeper::sweep_releasing_class(mutable_dictionary, clean_up_dictionary);
    methods(
        dictionary,
        &[
            ("init", dictionary_init as usize),
            (
                "initWithObjects:forKeys:count:",
                dictionary_init_objects_keys_count as usize,
            ),
            ("initWithDictionary:", dictionary_init_with_dictionary as usize),
            (
                "initWithDictionary:copyItems:",
                dictionary_init_with_dictionary_copy as usize,
            ),
            ("objectForKey:", dictionary_object_for_key as usize),
            ("objectForKeyedSubscript:", dictionary_subscript as usize),
            ("valueForKey:", dictionary_value_for_key as usize),
            ("getObjects:andKeys:", dictionary_get_objects_and_keys as usize),
            ("getObjects:andKeys:count:", dictionary_get_some as usize),
            ("count", dictionary_count as usize),
            ("allKeys", dictionary_all_keys as usize),
            ("allValues", dictionary_all_values as usize),
            ("copyWithZone:", dictionary_copy as usize),
            ("mutableCopyWithZone:", dictionary_mutable_copy as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                dictionary_enumerate as usize,
            ),
            ("initWithObjectsAndKeys:", ios_dict_init_with_objects_and_keys as usize),
        ],
    );
    class_methods(
        dictionary,
        &[
            ("dictionary", dictionary_empty as usize),
            ("dictionaryWithObject:forKey:", dictionary_with_object_for_key as usize),
            (
                "dictionaryWithObjects:forKeys:count:",
                dictionary_with_objects_keys_count as usize,
            ),
            ("dictionaryWithObjectsAndKeys:", ios_dict_with_objects_and_keys as usize),
            ("dictionaryWithDictionary:", dictionary_with_dictionary as usize),
        ],
    );
    methods(
        mutable_dictionary,
        &[
            ("setObject:forKey:", dictionary_set as usize),
            ("setObject:forKeyedSubscript:", dictionary_set_subscript as usize),
            ("setValue:forKey:", dictionary_set_value as usize),
            ("removeObjectForKey:", dictionary_remove as usize),
            ("removeObjectsForKeys:", dictionary_remove_keys as usize),
            ("removeAllObjects", dictionary_remove_all as usize),
            ("addEntriesFromDictionary:", dictionary_add_entries as usize),
            ("setDictionary:", dictionary_set_dictionary as usize),
            ("initWithCapacity:", dictionary_init_capacity as usize),
        ],
    );
    class_methods(
        mutable_dictionary,
        &[("dictionaryWithCapacity:", dictionary_with_capacity as usize)],
    );
}

#[cfg(feature = "own_tests")]
pub(super) fn init_with_objects_and_keys_address() -> usize {
    ios_dict_init_with_objects_and_keys as usize
}

#[no_mangle]
pub(super) extern "C" fn ios_dict_with_objects_and_keys_impl(
    class: Class,
    _: Sel,
    first: Id,
    arguments: *const u64,
) -> Id {
    let list = nil_terminated(first, arguments);
    let (values, keys): (Vec<Id>, Vec<Id>) = list.chunks_exact(2).map(|pair| (pair[0], pair[1])).unzip();
    let given = [values.as_ptr() as usize, keys.as_ptr() as usize, keys.len()];
    make_with_initializer(class, &[(INITIALIZER, &given)]).unwrap_or_else(|| {
        counted::autorelease(fill_objects_and_keys(runtime::alloc_instance(class), first, arguments))
    })
}

#[no_mangle]
pub(super) extern "C" fn ios_dict_init_with_objects_and_keys_impl(
    this: Id,
    _: Sel,
    first: Id,
    arguments: *const u64,
) -> Id {
    fill_objects_and_keys(this, first, arguments)
}

pub(super) extern "C" fn dictionary_init(this: Id, _: Sel) -> Id {
    pairs(this);
    this
}

/// Initializes a dictionary from parallel key/value buffers, raising on nil entries.
pub(super) extern "C" fn dictionary_init_objects_keys_count(
    this: Id,
    _: Sel,
    values: *const Id,
    keys: *const Id,
    count: usize,
) -> Id {
    for index in 0..count {
        let (key, value) = unsafe { (*keys.add(index), *values.add(index)) };
        if key == 0 || value == 0 {
            let what = if value == 0 { "object" } else { "key" };
            raise_named(
                "NSInvalidArgumentException",
                format!(
                    "*** -[NSDictionary initWithObjects:forKeys:count:]: attempt to insert nil {what} from objects[{index}]"
                ),
            );
            return 0;
        }
    }
    fill(this, Vec::new());
    for index in 0..count {
        let (key, value) = unsafe { (*keys.add(index), *values.add(index)) };
        add_pair(this, value, key);
    }
    this
}

pub(super) extern "C" fn dictionary_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    stored_value(this, key)
}

extern "C" fn dictionary_subscript(this: Id, _: Sel, key: Id) -> Id {
    dictionary_get(this, key)
}

/// `dictionary[key] = value` is `-setObject:forKey:`, which a subclass has of its own; nil removes.
extern "C" fn dictionary_set_subscript(this: Id, selector: Sel, value: Id, key: Id) {
    if key == 0 {
        return raise_named(
            "NSInvalidArgumentException",
            "*** -[NSMutableDictionary setObject:forKeyedSubscript:]: key cannot be nil".into(),
        );
    }
    if value == 0 {
        runtime::send(this, "removeObjectForKey:", &[key]);
    } else if our_table(this) {
        dictionary_set(this, selector, value, key);
    } else {
        runtime::send(this, "setObject:forKey:", &[value, key]);
    }
}

pub(super) extern "C" fn dictionary_remove(this: Id, _: Sel, key: Id) {
    if key == 0 {
        return raise_named(
            "NSInvalidArgumentException",
            "*** -[NSMutableDictionary removeObjectForKey:]: key cannot be nil".into(),
        );
    }
    if let Some(place) = find(shown(this), key) {
        let (removed_key, removed_value) = pairs(this).remove(place);
        let_go_all(&[removed_key, removed_value]);
    }
}

pub(super) extern "C" fn dictionary_remove_all(this: Id, _: Sel) {
    if our_table(this) {
        let removed = std::mem::take(pairs(this));
        removed
            .iter()
            .for_each(|&(removed_key, removed_value)| let_go_all(&[removed_key, removed_value]));
    } else {
        for key in dictionary_keys(this) {
            runtime::send(this, "removeObjectForKey:", &[key]);
        }
    }
}

/// Reports whether a dictionary keeps its entries in our storage rather than overriding primitives.
pub(super) fn our_table(object: Id) -> bool {
    let class = isa(object);
    let ours = classes();
    class == ours.dictionary
        || class == ours.mutable_dictionary
        || (keeps_our_storage(object, &COUNT_SELECTOR, dictionary_count as usize)
            && keeps_our_storage(object, &OBJECT_FOR_KEY_SELECTOR, dictionary_object_for_key as usize))
}

/// Returns a dictionary's keys, using `keyEnumerator` for foreign subclasses.
fn dictionary_keys(object: Id) -> Vec<Id> {
    if object == 0 {
        return Vec::new();
    }
    if !our_table(object) && answers(object, "keyEnumerator") {
        let keys = runtime::send(object, "keyEnumerator", &[]);
        return std::iter::from_fn(|| Some(runtime::send(keys, "nextObject", &[])).filter(|&key| key != 0)).collect();
    }
    shown(object).in_order().into_iter().map(|(key, _)| key).collect()
}

/// Fills a dictionary from a nil-terminated `value, key, value, key...` variadic list.
fn fill_objects_and_keys(object: Id, first: Id, arguments: *const u64) -> Id {
    let list = nil_terminated(first, arguments);
    fill(object, Vec::new());
    for pair in list.chunks(2) {
        if let [value, key] = pair {
            add_pair(object, *value, *key);
        }
    }
    object
}

extern "C" fn dictionary_empty(class: Class, _: Sel) -> Id {
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[0, 0, 0]), ("init", &[])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    pairs(object);
    counted::autorelease(object)
}

extern "C" fn dictionary_with_capacity(class: Class, _: Sel, capacity: usize) -> Id {
    make_with_initializer(class, &[("initWithCapacity:", &[capacity])]).unwrap_or_else(|| dictionary_empty(class, 0))
}

extern "C" fn dictionary_init_capacity(this: Id, _: Sel, _capacity: usize) -> Id {
    pairs(this);
    this
}

extern "C" fn dictionary_with_object_for_key(class: Class, _: Sel, value: Id, key: Id) -> Id {
    let given = [&value as *const Id as usize, &key as *const Id as usize, 1];
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &given)]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    keep_all(&[key, value]);
    fill(object, vec![(key, value)]);
    counted::autorelease(object)
}

extern "C" fn dictionary_with_objects_keys_count(
    class: Class,
    _: Sel,
    values: *const Id,
    keys: *const Id,
    count: usize,
) -> Id {
    make_with_initializer(class, &[(INITIALIZER, &[values as usize, keys as usize, count])]).unwrap_or_else(|| {
        counted::autorelease(dictionary_init_objects_keys_count(
            runtime::alloc_instance(class),
            0,
            values,
            keys,
            count,
        ))
    })
}

extern "C" fn dictionary_with_dictionary(class: Class, _: Sel, other: Id) -> Id {
    let list = dictionary_pairs(other);
    let (keys, values): (Vec<Id>, Vec<Id>) = list.iter().copied().unzip();
    let given = [values.as_ptr() as usize, keys.as_ptr() as usize, keys.len()];
    if let Some(made) = make_with_initializer(class, &[("initWithDictionary:", &[other]), (INITIALIZER, &given)]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    list.iter().for_each(|&(key, value)| keep_all(&[key, value]));
    fill(object, list);
    counted::autorelease(object)
}

extern "C" fn dictionary_init_with_dictionary(this: Id, _: Sel, other: Id) -> Id {
    let list = dictionary_pairs(other);
    list.iter().for_each(|&(key, value)| keep_all(&[key, value]));
    fill(this, list);
    this
}

extern "C" fn dictionary_init_with_dictionary_copy(this: Id, _: Sel, other: Id, copy_items: u8) -> Id {
    let mut list = dictionary_pairs(other);
    for (key, value) in list.iter_mut() {
        // A copied value is already owned by the new dictionary.
        if copy_items != 0 {
            *value = runtime::send(*value, "copy", &[]);
            keep_all(&[*key]);
        } else {
            keep_all(&[*key, *value]);
        }
    }
    fill(this, list);
    this
}

extern "C" fn dictionary_count(this: Id, _: Sel) -> usize {
    shown(this).len()
}

extern "C" fn dictionary_all_keys(this: Id, _: Sel) -> Id {
    array_from(&dictionary_keys(this))
}

extern "C" fn dictionary_all_values(this: Id, _: Sel) -> Id {
    let values: Vec<Id> = dictionary_pairs(this).into_iter().map(|(_, value)| value).collect();
    array_from(&values)
}

/// Dispatches `-objectForKey:`, or forwards keys prefixed with `@` (such as `@count`) to `NSObject`.
extern "C" fn dictionary_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    if string::is_string(key) {
        if let Some(rest) = string::get(key).strip_prefix('@') {
            let selector = runtime::sel("valueForKey:");
            let object_class = runtime::class_named("NSObject");
            let found = lock().lookup(object_class, selector);
            if let Some(implementation) = found {
                let value_for_key: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(implementation) };
                return value_for_key(this, selector, string::make(rest));
            }
        }
    }
    runtime::send(this, "objectForKey:", &[key])
}

/// Copies the key (`NSCopying`) and stores `(key, value)`, raising on nil key or value.
extern "C" fn dictionary_set(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return raise_named(
            "NSInvalidArgumentException",
            "*** -[NSMutableDictionary setObject:forKey:]: key cannot be nil".into(),
        );
    }
    if value == 0 {
        let key_text = string::describe(key);
        return raise_named(
            "NSInvalidArgumentException",
            format!("*** -[NSMutableDictionary setObject:forKey:]: object cannot be nil (key: {key_text})"),
        );
    }
    if string::is_immutable_plain_string(key) || is_plain_number(key) {
        store_pair(this, value, key);
        return;
    }
    if string::is_plain_mutable_string(key) {
        let copied_key = string::make_units(string::units(key));
        store_pair(this, value, copied_key);
        counted::release(copied_key);
        return;
    }
    let copies = string::is_string(key) || runtime::responds(key, "copyWithZone:");
    let copied_key = if copies {
        runtime::send(key, "copyWithZone:", &[0])
    } else {
        // Apple raises when a key does not adopt NSCopying; we warn once and keep it as-is.
        static WARNED: Once = Once::new();
        WARNED.call_once(|| {
            crate::log!(
                "NSMutableDictionary: a {} key can't be copied; kept as it is",
                string::describe_class_of(key)
            )
        });
        key
    };
    store_pair(this, value, copied_key);
    if copies {
        counted::release_new_copy(key, copied_key);
    }
}

extern "C" fn dictionary_remove_keys(this: Id, _: Sel, keys: Id) {
    for key in array_items(keys) {
        runtime::send(this, "removeObjectForKey:", &[key]);
    }
}

/// Implements `setValue:forKey:` on a dictionary: a nil value removes the key.
extern "C" fn dictionary_set_value(this: Id, _: Sel, value: Id, key: Id) {
    if value == 0 {
        runtime::send(this, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(this, "setObject:forKey:", &[value, key]);
    }
}

extern "C" fn dictionary_add_entries(this: Id, _: Sel, other: Id) {
    for (key, value) in dictionary_pairs(other) {
        runtime::send(this, "setObject:forKey:", &[value, key]);
    }
}

extern "C" fn dictionary_set_dictionary(this: Id, selector: Sel, other: Id) {
    let entries = if other == 0 {
        Vec::new()
    } else {
        dictionary_pairs(other)
    };
    dictionary_remove_all(this, selector);
    for (key, value) in entries {
        runtime::send(this, "setObject:forKey:", &[value, key]);
    }
}

/// Returns a retained self for immutable `NSDictionary` and an immutable copy for mutable subclasses.
extern "C" fn dictionary_copy(this: Id, _: Sel, _zone: usize) -> Id {
    if isa(this) == classes().dictionary {
        return counted::retain(this);
    }
    dictionary_from(&dictionary_pairs(this))
}

/// Copies values and keys into caller buffers in matching hash-table order.
extern "C" fn dictionary_get_objects_and_keys(this: Id, selector: Sel, values: *mut Id, keys: *mut Id) {
    dictionary_get_some(this, selector, values, keys, usize::MAX);
}

/// Writes at most `count` values and keys; either list may be left out.
extern "C" fn dictionary_get_some(this: Id, _: Sel, values: *mut Id, keys: *mut Id, count: usize) {
    for (index, (key, value)) in dictionary_pairs(this).into_iter().take(count).enumerate() {
        unsafe {
            if !values.is_null() {
                *values.add(index) = value;
            }
            if !keys.is_null() {
                *keys.add(index) = key;
            }
        }
    }
}

extern "C" fn dictionary_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(classes().mutable_dictionary);
    let entries = dictionary_pairs(this);
    entries.iter().for_each(|&(key, value)| keep_all(&[key, value]));
    fill(object, entries);
    object
}

extern "C" fn dictionary_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    let start = unsafe { (*state)[0] };
    let (keys, mutations): (Vec<Id>, usize) = if our_table(this) {
        let table = shown(this);
        let part = table.part_in_order(start, length);
        (
            part.into_iter().map(|(key, _)| key).collect(),
            table.mutations_address(),
        )
    } else {
        (dictionary_keys(this).into_iter().skip(start).take(length).collect(), 0)
    };
    hand_out_tracked(&keys, state, buffer, mutations)
}

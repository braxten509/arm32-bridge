//! Core `NSDictionary` and `NSMutableDictionary` storage, lookup, mutation, and fast enumeration.
//!
//! Used by `super::register`, `super::{cache, dictionary_operations, enumerator}`, and callers
//! across Apple frameworks (via `dictionary_from`, `dictionary_get`, `dictionary_pairs`, and
//! `is_dictionary`). Foreign class-cluster subclasses are accessed through their primitive methods.
//!
//! Uses `super::{array, hash_order}` helpers, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::libc::variadic`.
//!
//! Main parts, in order: primitive selector and variadic trampolines, public dictionary helpers,
//! sibling helpers and `register_methods`, and core `NSDictionary`/`NSMutableDictionary` methods.

use std::sync::{Once, OnceLock};

use super::array::{array_from, array_items};
use super::hash_order::hash_order;
use super::subclasses::make_with_initializer;
use super::{
    answers, classes, isa, keep_all, keeps_our_storage, keys_equal, let_go_all, nil_terminated, raise_named,
    PrimitiveSelector, COUNT_SELECTOR, PAYLOAD_OFFSET,
};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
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

/// Creates a new immutable `NSDictionary` holding and retaining every `(key, value)` pair.
pub fn dictionary_from(list: &[(Id, Id)]) -> Id {
    let object = runtime::alloc_instance(classes().dictionary);
    list.iter().for_each(|&(key, value)| keep_all(&[key, value]));
    *pairs(object) = list.to_vec();
    object
}

/// Reports whether `object` is an instance of `NSDictionary` or any subclass.
pub fn is_dictionary(object: Id) -> bool {
    let runtime_state = lock();
    object != 0 && runtime_state.is_subclass(runtime_state.class_of(object), classes().dictionary)
}

/// Looks up `key` in any dictionary; one with storage of its own (Swift's are) is asked.
pub fn dictionary_get(object: Id, key: Id) -> Id {
    if object != 0 && !our_table(object) {
        return runtime::send(object, "objectForKey:", &[key]);
    }
    stored_value(object, key)
}

/// Looks up `key` in our own storage, without a message.
fn stored_value(object: Id, key: Id) -> Id {
    if object == 0 {
        return 0;
    }
    match find_key(object, key) {
        Some(found) => pairs(object)
            .iter()
            .find(|(stored_key, _)| *stored_key == found)
            .map(|(_, value)| *value)
            .unwrap_or(0),
        None => 0,
    }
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
    let list = pairs(object).clone();
    let ordered = hash_order(&list.iter().map(|(key, _)| *key).collect::<Vec<_>>());
    ordered
        .into_iter()
        .map(|key| {
            list.iter()
                .find(|(stored_key, _)| *stored_key == key)
                .copied()
                .unwrap_or((key, 0))
        })
        .collect()
}

pub(super) fn pairs(object: Id) -> &'static mut Vec<(Id, Id)> {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Vec<(Id, Id)>;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Vec::new()));
        }
        &mut **slot
    }
}

/// Stores a `(key, value)` pair without copying the key (also used by `NSCache`).
pub(super) fn store_pair(this: Id, value: Id, key: Id) {
    let found = find_key(this, key);
    keep_all(&[key, value]);
    let list = pairs(this);
    match found.and_then(|matched| list.iter_mut().find(|(stored_key, _)| *stored_key == matched)) {
        Some(entry) => {
            // Release the replaced value and unused incoming key (the stored key stays).
            let old = std::mem::replace(&mut entry.1, value);
            let_go_all(&[old, key]);
        }
        None => list.push((key, value)),
    }
}

pub(super) fn register_methods(dictionary: Class, mutable_dictionary: Class) {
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

#[cfg(test)]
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
    make_with_initializer(class, &[(INITIALIZER, &given)])
        .unwrap_or_else(|| fill_objects_and_keys(runtime::alloc_instance(class), first, arguments))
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
    let list = pairs(this);
    list.clear();
    for index in 0..count {
        let (key, value) = unsafe { (*keys.add(index), *values.add(index)) };
        list.retain(|(stored_key, _)| !keys_equal(*stored_key, key));
        keep_all(&[key, value]);
        list.push((key, value));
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
    if value == 0 {
        runtime::send(this, "removeObjectForKey:", &[key]);
    } else if our_table(this) {
        dictionary_set(this, selector, value, key);
    } else {
        runtime::send(this, "setObject:forKey:", &[value, key]);
    }
}

pub(super) extern "C" fn dictionary_remove(this: Id, _: Sel, key: Id) {
    if let Some(found) = find_key(this, key) {
        let list = pairs(this);
        if let Some(at) = list.iter().position(|(stored_key, _)| *stored_key == found) {
            let (removed_key, removed_value) = list.remove(at);
            let_go_all(&[removed_key, removed_value]);
        }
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
fn our_table(object: Id) -> bool {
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
    hash_order(&pairs(object).iter().map(|(key, _)| *key).collect::<Vec<_>>())
}

/// Finds a matching key without borrowing the entry list while game `-isEqual:` code executes.
fn find_key(object: Id, key: Id) -> Option<Id> {
    let keys: Vec<Id> = pairs(object).iter().map(|(stored_key, _)| *stored_key).collect();
    if let Some(&same) = keys.iter().find(|&&stored_key| stored_key == key) {
        return Some(same);
    }
    // Plain NSString keys compare UTF-16 units in place; custom keys fall back to `-isEqual:`.
    let mut memo = Vec::new();
    let mut key_text = string::plain_units(key);
    keys.into_iter().find(
        |&stored_key| match key_text.zip(string::plain_units_memo(stored_key, &mut memo)) {
            Some((left, right)) => unsafe { *left == *right },
            None => {
                let same = keys_equal(stored_key, key);
                key_text = string::plain_units(key);
                same
            }
        },
    )
}

/// Fills a dictionary from a nil-terminated `value, key, value, key...` variadic list.
fn fill_objects_and_keys(object: Id, first: Id, arguments: *const u64) -> Id {
    let list = nil_terminated(first, arguments);
    let store = pairs(object);
    store.clear();
    for pair in list.chunks(2) {
        if let [value, key] = pair {
            store.retain(|(stored_key, _)| !keys_equal(*stored_key, *key));
            keep_all(&[*key, *value]);
            store.push((*key, *value));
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
    object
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
    pairs(object).push((key, value));
    object
}

extern "C" fn dictionary_with_objects_keys_count(
    class: Class,
    _: Sel,
    values: *const Id,
    keys: *const Id,
    count: usize,
) -> Id {
    make_with_initializer(class, &[(INITIALIZER, &[values as usize, keys as usize, count])])
        .unwrap_or_else(|| dictionary_init_objects_keys_count(runtime::alloc_instance(class), 0, values, keys, count))
}

extern "C" fn dictionary_with_dictionary(class: Class, _: Sel, other: Id) -> Id {
    let list = dictionary_pairs(other);
    let (keys, values): (Vec<Id>, Vec<Id>) = list.iter().copied().unzip();
    let given = [values.as_ptr() as usize, keys.as_ptr() as usize, keys.len()];
    if let Some(made) = make_with_initializer(class, &[("initWithDictionary:", &[other]), (INITIALIZER, &given)]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    *pairs(object) = list;
    pairs(object).iter().for_each(|&(key, value)| keep_all(&[key, value]));
    object
}

extern "C" fn dictionary_init_with_dictionary(this: Id, _: Sel, other: Id) -> Id {
    *pairs(this) = dictionary_pairs(other);
    pairs(this).iter().for_each(|&(key, value)| keep_all(&[key, value]));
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
    *pairs(this) = list;
    this
}

extern "C" fn dictionary_count(this: Id, _: Sel) -> usize {
    pairs(this).len()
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
    if value == 0 || key == 0 {
        let what = if value == 0 { "object" } else { "key" };
        return raise_named(
            "NSInvalidArgumentException",
            format!("*** -[NSMutableDictionary setObject:forKey:]: {what} cannot be nil"),
        );
    }
    let copied_key = if string::is_string(key) || runtime::responds(key, "copyWithZone:") {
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
    if runtime::lock().class_of(this) == classes().dictionary {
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
    *pairs(object) = entries;
    object
}

extern "C" fn dictionary_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    unsafe {
        let start = (*state)[0];
        let keys = dictionary_keys(this);
        let total = keys.len();
        if start >= total {
            return 0;
        }
        let count = (total - start).min(length.max(1));
        for index in 0..count {
            *buffer.add(index) = keys[start + index];
        }
        (*state)[0] = start + count;
        (*state)[1] = buffer as usize;
        (*state)[2] = (&(*state)[3]) as *const usize as usize;
        count
    }
}

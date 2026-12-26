//! Dynamic CoreFoundation runtime type ID registry and reference-counted class binder.
//!
//! Used by `core_data::keychain` (in `CFGetTypeID`) and by Apple frameworks such as ImageIO,
//! CoreGraphics, CoreText, CFNetwork, and CoreFoundation to assign unique `CFTypeID` values and
//! wire reference counting onto Objective-C wrapper classes in one shared place.
//!
//! Uses `super::{counted, object}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and global lookup table, public registration and lookup
//! functions, and shared Objective-C reference-counting method trampolines.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};

use super::counted;
use super::object::methods;
use crate::apple_objects::runtime::{lock, Class, Id, Sel};

/// First dynamic `CFTypeID`, leaving `1..100` reserved for CoreFoundation's built-in type IDs.
const FIRST_DYNAMIC_TYPE_ID: usize = 100;

static NEXT_TYPE_ID: AtomicUsize = AtomicUsize::new(FIRST_DYNAMIC_TYPE_ID);
static CLASS_TYPE_IDS: OnceLock<RwLock<HashMap<Class, usize>>> = OnceLock::new();

/// Assigns and remembers a unique `CFTypeID` for `class`, returning the existing one if registered.
pub fn register(class: Class) -> usize {
    let table = CLASS_TYPE_IDS.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(&existing) = table
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&class)
    {
        return existing;
    }
    let mut writer = table.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    *writer
        .entry(class)
        .or_insert_with(|| NEXT_TYPE_ID.fetch_add(1, Ordering::Relaxed))
}

/// Registers an explicit `type_id` for `class` so `CFGetTypeID` recognizes its instances.
pub fn register_fixed(class: Class, type_id: usize) {
    let table = CLASS_TYPE_IDS.get_or_init(|| RwLock::new(HashMap::new()));
    table
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(class, type_id);
}

/// Enables reference counting and Objective-C retain/release methods on `class`, returning its type ID.
pub fn bind_counted_class(class: Class) -> usize {
    counted::count_class(class);
    methods(
        class,
        &[
            ("retain", retain_method as usize),
            ("release", release_method as usize),
            ("autorelease", autorelease_method as usize),
            ("retainCount", retain_count_method as usize),
        ],
    );
    register(class)
}

/// Returns the Objective-C class name registered for `type_id`, if any.
pub fn class_name_for_type_id(type_id: usize) -> Option<String> {
    let table = CLASS_TYPE_IDS.get()?;
    let reader = table.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (&class, _) = reader.iter().find(|(_, &stored)| stored == type_id)?;
    Some(lock().class_name(class))
}

/// Returns the registered `CFTypeID` for `object` (walking its superclass chain), or `None`.
pub fn type_id_of(object: Id) -> Option<usize> {
    if object == 0 {
        return None;
    }
    let table = CLASS_TYPE_IDS.get()?;
    let reader = table.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let runtime_state = lock();
    let mut current = runtime_state.class_of(object);
    while current != 0 {
        if let Some(&type_id) = reader.get(&current) {
            return Some(type_id);
        }
        current = runtime_state
            .classes
            .get(&current)
            .map_or(0, |record| record.superclass);
    }
    None
}

extern "C" fn retain_method(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn release_method(this: Id, _: Sel) {
    counted::root_release(this)
}

extern "C" fn autorelease_method(this: Id, _: Sel) -> Id {
    counted::root_autorelease(this)
}

extern "C" fn retain_count_method(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

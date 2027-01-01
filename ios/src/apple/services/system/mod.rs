//! System services: keyed object archiving, time zones, pasteboard, and motion sensors.
//!
//! Used by `crate::apple::register`, `crate::apple::shared::object`, `crate::apple::core_data::collections`,
//! and `crate::iphone_32bit::objects::wire` (via `GuestMemory` and `type_size`).
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: submodule declarations and public/crate re-exports, shared coder
//! constants, `register`, shared coder state helpers, and `NSObject` coder methods.

mod archiver;
pub mod encoding;
pub mod saved_classes;
pub mod saved_entries;
mod secure_archives;
pub mod time_zone;
pub mod unarchiver;

#[cfg(feature = "own_tests")]
mod archive_tests;

pub use secure_archives::register_careful_classes;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub use encoding::{guest_memory, set_guest_memory, GuestMemory};
pub(crate) use encoding::{guest_memory_at, type_size};

/// Objects nested deeper than this are treated as runaway recursion.
pub(super) const MAX_DEPTH: usize = 256;

/// Byte offset of the Rust state pointer inside coder instances.
const STATE_OFFSET: usize = 8;

/// Registers keyed coders, `NSObject` coding hooks, time zones, pasteboard, and motion sensors.
pub fn register() {
    if runtime::class_named("NSCoder") == 0 {
        define_class("NSCoder", "NSObject", 8);
    }
    methods(
        runtime::class_named("NSCoder"),
        &[
            ("decodeObjectOfClass:forKey:", decode_untyped as usize),
            ("decodeObjectOfClasses:forKey:", decode_untyped as usize),
        ],
    );
    archiver::register();
    unarchiver::register();
    secure_archives::register();

    let object = runtime::class_named("NSObject");
    methods(
        object,
        &[
            ("classForCoder", class_for_coder as usize),
            ("classForKeyedArchiver", class_for_keyed_archiver as usize),
        ],
    );
    class_methods(
        object,
        &[
            ("version", class_version as usize),
            ("setVersion:", class_set_version as usize),
        ],
    );

    time_zone::register();
}

extern "C" fn decode_untyped(this: Id, _: Sel, _: Id, key: Id) -> Id {
    runtime::send(this, "decodeObjectForKey:", &[key])
}

pub(super) fn guard<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn state_of<T>(coder: Id) -> Option<&'static Mutex<T>> {
    let state = unsafe { *((coder + STATE_OFFSET) as *const *const Mutex<T>) };
    (!state.is_null()).then(|| unsafe { &*state })
}

pub(super) fn set_state<T>(coder: Id, state: T) {
    unsafe { *((coder + STATE_OFFSET) as *mut *mut Mutex<T>) = Box::into_raw(Box::new(Mutex::new(state))) };
}

/// Takes back what `set_state` gave a coder; nobody may still be using it.
pub(super) fn take_state<T>(coder: Id) -> Option<Box<Mutex<T>>> {
    let place = (coder + STATE_OFFSET) as *mut *mut Mutex<T>;
    let state = unsafe { std::mem::replace(&mut *place, std::ptr::null_mut()) };
    (!state.is_null()).then(|| unsafe { Box::from_raw(state) })
}

pub(super) fn new_coder(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

pub(super) fn is_kind(object: Id, class: &str) -> bool {
    let class = runtime::class_named(class);
    class != 0 && runtime::send(object, "isKindOfClass:", &[class]) & 0xFF != 0
}

/// `-[NSObject classForCoder]`: returns the receiver's own class.
extern "C" fn class_for_coder(this: Id, _: Sel) -> Class {
    runtime::send(this, "class", &[])
}

/// `-[NSObject classForKeyedArchiver]`: forwards to `-classForCoder`.
extern "C" fn class_for_keyed_archiver(this: Id, _: Sel) -> Class {
    runtime::send(this, "classForCoder", &[])
}

fn class_versions() -> &'static Mutex<HashMap<Class, isize>> {
    static VERSIONS: OnceLock<Mutex<HashMap<Class, isize>>> = OnceLock::new();
    VERSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `+[NSObject version]`: returns the class's version (0 by default).
extern "C" fn class_version(class: Class, _: Sel) -> isize {
    class_versions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&class)
        .copied()
        .unwrap_or(0)
}

/// `+[NSObject setVersion:]`: records the class's archive version number.
extern "C" fn class_set_version(class: Class, _: Sel, version: isize) {
    class_versions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(class, version);
}

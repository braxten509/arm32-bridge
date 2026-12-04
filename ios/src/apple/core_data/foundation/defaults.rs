//! `NSUserDefaults` preference storage backed by XML property lists and deferred autosave.
//!
//! Used by `super::{notifications, register, foundation_tests}` and games persisting user settings.
//! Uses `super::bundle`, `crate::apple::core_data::{collections, plist, run_loop, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::apple_system::libc`.
//!
//! Main parts, in order: save delay and locking globals, `Defaults` struct, `save_changed_defaults`
//! and `register`, internal read/write helpers, and `NSUserDefaults` Objective-C method handlers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use super::bundle::{bundle_identifier, home};
use crate::apple::core_data::{collections, plist, run_loop, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::libc::parking::Reentrant;

const DEFAULTS_INSTANCE_SIZE: usize = 8;

/// Delay in seconds before unsaved preference edits flush automatically on the main loop.
const DEFAULTS_SAVE_DELAY: f64 = 5.0;

static DEFAULTS: Mutex<Option<Defaults>> = Mutex::new(None);
static DEFAULTS_OBJECT: OnceLock<Id> = OnceLock::new();

/// Reentrant lock serializing all reads, edits, and disk saves of `NSUserDefaults`.
///
/// Reentrancy allows a key's `-isEqual:` implementation to read defaults without deadlocking while
/// keeping atomic save writes isolated from concurrent threads.
static DEFAULTS_LOCK: Reentrant = Reentrant::new();

/// Whether preferences have changed since the last successful write to disk.
static DEFAULTS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Override path used by unit tests so tests never write into the real app home folder.
#[cfg(test)]
pub(super) static TEST_DEFAULTS_PATH: Mutex<Option<String>> = Mutex::new(None);

struct Defaults {
    values: Id,
    registered: Id,
}

/// Flushes user defaults to disk if any setting has changed since the last save.
pub fn save_changed_defaults() {
    if DEFAULTS_CHANGED.load(Ordering::SeqCst) {
        defaults_synchronize(0, 0);
    }
}

/// Registers the `NSUserDefaults` class and its read/write/persistence methods.
pub(super) fn register() {
    let defaults = define_class("NSUserDefaults", "NSObject", DEFAULTS_INSTANCE_SIZE);
    class_methods(defaults, &[("standardUserDefaults", standard_defaults as usize)]);
    methods(
        defaults,
        &[
            ("objectForKey:", defaults_object_for_key as usize),
            ("valueForKey:", defaults_object_for_key as usize),
            ("stringForKey:", defaults_string_for_key as usize),
            ("arrayForKey:", defaults_typed_object as usize),
            ("dictionaryForKey:", defaults_typed_object as usize),
            ("dataForKey:", defaults_typed_object as usize),
            ("boolForKey:", defaults_bool as usize),
            ("integerForKey:", defaults_integer as usize),
            ("floatForKey:", defaults_float as usize),
            ("doubleForKey:", defaults_double as usize),
            ("setObject:forKey:", defaults_set_object as usize),
            ("setValue:forKey:", defaults_set_object as usize),
            ("setBool:forKey:", defaults_set_bool as usize),
            ("setInteger:forKey:", defaults_set_integer as usize),
            ("setFloat:forKey:", defaults_set_float as usize),
            ("setDouble:forKey:", defaults_set_double as usize),
            ("removeObjectForKey:", defaults_remove as usize),
            ("registerDefaults:", defaults_register as usize),
            ("synchronize", defaults_synchronize as usize),
            ("dictionaryRepresentation", defaults_dictionary as usize),
            ("persistentDomainForName:", defaults_persistent_domain as usize),
            ("setPersistentDomain:forName:", defaults_set_persistent_domain as usize),
            (
                "removePersistentDomainForName:",
                defaults_remove_persistent_domain as usize,
            ),
        ],
    );
}

fn defaults_path() -> String {
    #[cfg(test)]
    if let Some(path) = TEST_DEFAULTS_PATH.lock().unwrap().clone() {
        return path;
    }
    format!("{}/Library/Preferences/{}.plist", home(), bundle_identifier())
}

fn with_defaults<R>(action: impl FnOnce(&mut Defaults) -> R) -> R {
    let mut guard = DEFAULTS.lock().unwrap();
    if guard.is_none() {
        // Loaded values stay immutable inside the mutable root dictionary, matching Apple.
        let values = std::fs::read(defaults_path())
            .ok()
            .and_then(|bytes| plist::parse(&bytes))
            .map(|parsed| plist::to_immutable_object(&parsed))
            .filter(|&object| collections::is_dictionary(object))
            .map(|object| runtime::send(object, "mutableCopy", &[]))
            .unwrap_or_else(|| runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]));
        let registered = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
        *guard = Some(Defaults { values, registered });
    }
    action(guard.as_mut().unwrap())
}

fn locked_defaults<R>(work: impl FnOnce() -> R) -> R {
    DEFAULTS_LOCK.enter();
    let result = work();
    DEFAULTS_LOCK.exit();
    result
}

fn defaults_get(key: Id) -> Id {
    locked_defaults(|| {
        let (values, registered) = with_defaults(|defaults| (defaults.values, defaults.registered));
        let value = collections::dictionary_get(values, key);
        if value != 0 {
            value
        } else {
            collections::dictionary_get(registered, key)
        }
    })
}

/// Stores an immutable property-list deep copy of `value` for `key`, rejecting non-plist values.
fn defaults_set(key: Id, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        match plist::from_object(value) {
            Some(list) => plist::to_immutable_object(&list),
            None => {
                crate::log!(
                    "NSUserDefaults: {} for key {} is not a property list; not stored",
                    string::describe(value),
                    string::describe(key)
                );
                return;
            }
        }
    };
    locked_defaults(|| {
        let values = with_defaults(|defaults| defaults.values);
        if copy == 0 {
            runtime::send(values, "removeObjectForKey:", &[key]);
        } else {
            runtime::send(values, "setObject:forKey:", &[copy, key]);
        }
        defaults_changed();
    });
}

fn defaults_changed() {
    if !DEFAULTS_CHANGED.swap(true, Ordering::SeqCst) {
        save_later();
    }
}

fn save_later() {
    run_loop::post_after(DEFAULTS_SAVE_DELAY, Box::new(save_changed_defaults));
}

fn number_of(value: Id) -> f64 {
    if collections::is_number(value) {
        collections::number_as_f64(value)
    } else if string::is_string(value) {
        let text = string::get(value);
        match text.as_str() {
            "YES" | "yes" | "true" => 1.0,
            _ => text.trim().parse().unwrap_or(0.0),
        }
    } else {
        0.0
    }
}

extern "C" fn standard_defaults(_: Class, _: Sel) -> Id {
    *DEFAULTS_OBJECT.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSUserDefaults")))
}

extern "C" fn defaults_object_for_key(_this: Id, _: Sel, key: Id) -> Id {
    defaults_get(key)
}

extern "C" fn defaults_string_for_key(_this: Id, _: Sel, key: Id) -> Id {
    let value = defaults_get(key);
    if string::is_string(value) {
        value
    } else if collections::is_number(value) {
        runtime::send(value, "stringValue", &[])
    } else {
        0
    }
}

extern "C" fn defaults_typed_object(_this: Id, _: Sel, key: Id) -> Id {
    defaults_get(key)
}

extern "C" fn defaults_bool(_this: Id, _: Sel, key: Id) -> bool {
    number_of(defaults_get(key)) != 0.0
}

extern "C" fn defaults_integer(_this: Id, _: Sel, key: Id) -> isize {
    number_of(defaults_get(key)) as isize
}

extern "C" fn defaults_float(_this: Id, _: Sel, key: Id) -> f32 {
    number_of(defaults_get(key)) as f32
}

extern "C" fn defaults_double(_this: Id, _: Sel, key: Id) -> f64 {
    number_of(defaults_get(key))
}

extern "C" fn defaults_set_object(_this: Id, _: Sel, value: Id, key: Id) {
    defaults_set(key, value);
}

extern "C" fn defaults_set_bool(_this: Id, _: Sel, value: u8, key: Id) {
    defaults_set(key, collections::number_bool(value != 0));
}

extern "C" fn defaults_set_integer(_this: Id, _: Sel, value: isize, key: Id) {
    defaults_set(key, collections::number_int(value as i64));
}

extern "C" fn defaults_set_float(_this: Id, _: Sel, value: f32, key: Id) {
    defaults_set(key, collections::number_float(value as f64));
}

extern "C" fn defaults_set_double(_this: Id, _: Sel, value: f64, key: Id) {
    defaults_set(key, collections::number_float(value));
}

extern "C" fn defaults_remove(_this: Id, _: Sel, key: Id) {
    defaults_set(key, 0);
}

extern "C" fn defaults_register(_this: Id, _: Sel, values: Id) {
    locked_defaults(|| {
        let registered = with_defaults(|defaults| defaults.registered);
        runtime::send(registered, "addEntriesFromDictionary:", &[values]);
    });
}

/// Atomically writes the preferences XML plist via a `.part` file, retrying later on failure.
extern "C" fn defaults_synchronize(_this: Id, _: Sel) -> bool {
    locked_defaults(|| {
        let values = with_defaults(|defaults| defaults.values);
        let written = match plist::from_object(values) {
            Some(value) => {
                let path = defaults_path();
                let temporary = format!("{path}.part");
                std::fs::write(&temporary, plist::to_xml(&value))
                    .and_then(|_| std::fs::rename(&temporary, &path))
                    .is_ok()
            }
            None => false,
        };
        if written {
            DEFAULTS_CHANGED.store(false, Ordering::SeqCst);
        } else if DEFAULTS_CHANGED.load(Ordering::SeqCst) {
            save_later();
        }
        written
    })
}

extern "C" fn defaults_dictionary(_this: Id, _: Sel) -> Id {
    locked_defaults(|| {
        let (values, registered) = with_defaults(|defaults| (defaults.values, defaults.registered));
        let merged = runtime::send(registered, "mutableCopy", &[]);
        runtime::send(merged, "addEntriesFromDictionary:", &[values]);
        merged
    })
}

extern "C" fn defaults_persistent_domain(_this: Id, _: Sel, name: Id) -> Id {
    if string::get(name) != bundle_identifier() {
        return 0;
    }
    locked_defaults(|| {
        let values = with_defaults(|defaults| defaults.values);
        runtime::send(values, "copy", &[])
    })
}

extern "C" fn defaults_set_persistent_domain(_this: Id, _: Sel, domain: Id, name: Id) {
    if string::get(name) != bundle_identifier() {
        crate::log!("settings for another app ({}) were not saved", string::get(name));
        return;
    }
    let copy = runtime::send(domain, "mutableCopy", &[]);
    locked_defaults(|| {
        with_defaults(|defaults| defaults.values = copy);
        defaults_changed();
    });
}

extern "C" fn defaults_remove_persistent_domain(this: Id, selector: Sel, name: Id) {
    defaults_set_persistent_domain(this, selector, collections::dictionary_from(&[]), name);
}

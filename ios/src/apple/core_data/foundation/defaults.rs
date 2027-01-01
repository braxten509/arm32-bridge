//! `NSUserDefaults` preference storage backed by XML property lists and deferred autosave.
//!
//! Used by `super::{notifications, register, foundation_tests}` and games persisting user settings.
//! Uses `super::bundle`, `crate::apple::core_data::{collections, plist, run_loop, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::apple_system::libc`.
//!
//! Main parts, in order: save delay and locking globals, `Defaults` struct, `save_changed_defaults`
//! and `register`, internal read/write helpers, and `NSUserDefaults` Objective-C method handlers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::bundle::{bundle_identifier, home};
use super::defaults_shared;
use super::notifications;
use crate::apple::core_data::{collections, data, plist, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, kvo_active, kvo_notify, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::libc::parking::Reentrant;

const DEFAULTS_INSTANCE_SIZE: usize = 8;

/// Delay in seconds before unsaved preference edits flush automatically on the main loop.
const DEFAULTS_SAVE_DELAY: f64 = 5.0;
/// Maximum total time spent waiting on busy group locks during final background/shutdown flush.
const FINAL_GROUP_FLUSH_LIMIT: Duration = Duration::from_secs(2);

/// Keys of the global domain, which holds the phone's own settings.
const LANGUAGES_KEY: &str = "AppleLanguages";
const REGION_KEY: &str = "AppleLocale";

static DEFAULTS: Mutex<Option<Defaults>> = Mutex::new(None);
static DEFAULTS_OBJECT: OnceLock<Id> = OnceLock::new();
static SUITE_DEFAULTS: LazyLock<Mutex<HashMap<String, Defaults>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static INSTANCE_SUITES: LazyLock<Mutex<HashMap<Id, Option<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static INSTANCE_EXTRA_SUITES: LazyLock<Mutex<HashMap<Id, Vec<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Reentrant lock serializing all reads, edits, and disk saves of `NSUserDefaults`.
///
/// Reentrancy allows a key's `-isEqual:` implementation to read defaults without deadlocking while
/// keeping atomic save writes isolated from concurrent threads.
static DEFAULTS_LOCK: Reentrant = Reentrant::new();

/// Whether preferences have changed since the last successful write to disk.
static DEFAULTS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Override path used by unit tests so tests never write into the real app home folder.
#[cfg(feature = "own_tests")]
pub(super) static TEST_DEFAULTS_PATH: Mutex<Option<String>> = Mutex::new(None);

struct Defaults {
    values: Id,
    registered: Id,
    dirty: bool,
}

/// Flushes user defaults to disk if any setting has changed since the last save.
pub fn save_changed_defaults() {
    if DEFAULTS_CHANGED.load(Ordering::SeqCst) {
        defaults_synchronize(0, 0);
    }
}

/// Final background or shutdown flush: waits at most `FINAL_GROUP_FLUSH_LIMIT` in all for busy
/// group locks instead of scheduling a run-loop retry, spilling unwritten group edits if still busy.
pub fn save_changed_defaults_final() {
    if DEFAULTS_CHANGED.load(Ordering::SeqCst) {
        locked_defaults(|| {
            flush_all_defaults(Some(Instant::now() + FINAL_GROUP_FLUSH_LIMIT));
        });
    }
}

/// Registers the `NSUserDefaults` class and its read/write/persistence methods.
pub(super) fn register() {
    let defaults = define_class("NSUserDefaults", "NSObject", DEFAULTS_INSTANCE_SIZE);
    class_methods(defaults, &[("standardUserDefaults", standard_defaults as usize)]);
    methods(
        defaults,
        &[
            ("initWithSuiteName:", defaults_init_with_suite as usize),
            ("addSuiteNamed:", defaults_add_suite as usize),
            ("removeSuiteNamed:", defaults_remove_suite as usize),
            ("objectForKey:", defaults_object_for_key as usize),
            ("valueForKey:", defaults_object_for_key as usize),
            ("stringForKey:", defaults_string_for_key as usize),
            ("stringArrayForKey:", defaults_string_array_for_key as usize),
            ("arrayForKey:", defaults_typed_object as usize),
            ("dictionaryForKey:", defaults_typed_object as usize),
            ("dataForKey:", defaults_typed_object as usize),
            ("URLForKey:", defaults_url_for_key as usize),
            ("boolForKey:", defaults_bool as usize),
            ("integerForKey:", defaults_integer as usize),
            ("floatForKey:", defaults_float as usize),
            ("doubleForKey:", defaults_double as usize),
            ("setObject:forKey:", defaults_set_object as usize),
            ("setValue:forKey:", defaults_set_object as usize),
            ("setURL:forKey:", defaults_set_url as usize),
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

fn suite_name_for(instance: Id) -> Option<String> {
    if instance == 0 {
        return None;
    }
    INSTANCE_SUITES.lock().unwrap().get(&instance).cloned().flatten()
}

fn suite_path(suite: &str) -> String {
    if let Some(file) = defaults_shared::file_of(suite) {
        return file.to_string_lossy().into_owned();
    }
    let safe: String = suite
        .chars()
        .map(|character| {
            if character == '/' || character == '\\' || character == '\0' {
                '_'
            } else {
                character
            }
        })
        .collect();
    let safe = safe.replace("..", "_");
    format!("{}/Library/Preferences/{safe}.plist", home())
}

fn load_defaults_from(path: &str) -> Defaults {
    // Loaded values stay immutable inside the mutable root dictionary, matching Apple.
    let values = std::fs::read(path)
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
        .map(|parsed| plist::to_immutable_object(&parsed))
        .filter(|&object| collections::is_dictionary(object))
        .map(|object| runtime::send(object, "mutableCopy", &[]))
        .unwrap_or_else(|| runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]));
    let registered = runtime::send(collections::dictionary_from(&[]), "mutableCopy", &[]);
    Defaults {
        values,
        registered,
        dirty: false,
    }
}

fn defaults_path() -> String {
    #[cfg(feature = "own_tests")]
    if let Some(path) = TEST_DEFAULTS_PATH.lock().unwrap().clone() {
        return path;
    }
    format!("{}/Library/Preferences/{}.plist", home(), bundle_identifier())
}

fn with_defaults<R>(action: impl FnOnce(&mut Defaults) -> R) -> R {
    let mut guard = DEFAULTS.lock().unwrap();
    if guard.is_none() {
        *guard = Some(load_defaults_from(&defaults_path()));
    }
    action(guard.as_mut().unwrap())
}

fn with_suite_defaults<R>(suite: &str, action: impl FnOnce(&mut Defaults) -> R) -> R {
    // The lock is free while the dictionary is messaged.
    let known = SUITE_DEFAULTS
        .lock()
        .unwrap()
        .get(suite)
        .map(|defaults| defaults.values);
    if let Some(values) = known {
        defaults_shared::refresh(suite, values);
    }
    let mut guard = SUITE_DEFAULTS.lock().unwrap();
    let entry = guard.entry(suite.to_string()).or_insert_with(|| {
        let mut loaded = load_defaults_from(&suite_path(suite));
        if defaults_shared::load_into(suite, loaded.values) {
            loaded.dirty = true;
            defaults_changed();
        }
        loaded
    });
    action(entry)
}

fn with_instance_defaults<R>(this: Id, action: impl FnOnce(&mut Defaults) -> R) -> R {
    match suite_name_for(this) {
        Some(suite) => with_suite_defaults(&suite, action),
        None => with_defaults(action),
    }
}

fn locked_defaults<R>(work: impl FnOnce() -> R) -> R {
    DEFAULTS_LOCK.enter();
    let result = work();
    DEFAULTS_LOCK.exit();
    result
}

fn defaults_get(this: Id, key: Id) -> Id {
    locked_defaults(|| {
        let (values, registered) = with_instance_defaults(this, |defaults| (defaults.values, defaults.registered));
        let value = collections::dictionary_get(values, key);
        if value != 0 {
            return value;
        }
        let extra_suites = INSTANCE_EXTRA_SUITES
            .lock()
            .unwrap()
            .get(&this)
            .cloned()
            .unwrap_or_default();
        for suite in extra_suites {
            let suite_values = with_suite_defaults(&suite, |defaults| defaults.values);
            let found = collections::dictionary_get(suite_values, key);
            if found != 0 {
                return found;
            }
        }
        match global_setting(key) {
            0 => collections::dictionary_get(registered, key),
            found => found,
        }
    })
}

/// A setting of the phone itself, which every app can read: its languages and its region.
pub fn global_setting(key: Id) -> Id {
    if !string::is_string(key) {
        return 0;
    }
    let locale = || runtime::class_named("NSLocale");
    match string::get(key).as_str() {
        LANGUAGES_KEY => runtime::send(locale(), "preferredLanguages", &[]),
        REGION_KEY => {
            let current = runtime::send(locale(), "currentLocale", &[]);
            runtime::send(current, "localeIdentifier", &[])
        }
        _ => 0,
    }
}

/// All settings of the phone itself, as the global domain holds them.
fn global_domain() -> Id {
    let settings = [LANGUAGES_KEY, REGION_KEY].map(|name| {
        let key = string::hand_out(name);
        (key, global_setting(key))
    });
    collections::dictionary_from(&settings)
}

/// Stores a setting; who watches it hears only when it really became another one, as on iOS.
fn defaults_set(this: Id, key: Id, value: Id) {
    if kvo_active() && string::is_string(key) {
        let old = defaults_get(this, key);
        // The store may let go of it, and who watches is told of it afterwards.
        let old = if old == 0 {
            0
        } else {
            counted::autorelease(counted::retain(old))
        };
        store(this, key, value);
        let new = defaults_get(this, key);
        if !same(old, new) {
            kvo_notify(this, &string::get(key), old, new);
        }
    } else {
        store(this, key, value);
    }
}

fn same(one: Id, other: Id) -> bool {
    one == other || (one != 0 && other != 0 && runtime::send(one, "isEqual:", &[other]) & 0xFF != 0)
}

/// Stores an immutable property-list deep copy of `value` for `key`, rejecting non-plist values.
fn store(this: Id, key: Id, value: Id) {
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
        let values = with_instance_defaults(this, |defaults| {
            defaults.dirty = true;
            defaults.values
        });
        if copy == 0 {
            runtime::send(values, "removeObjectForKey:", &[key]);
        } else {
            runtime::send(values, "setObject:forKey:", &[copy, key]);
        }
        // A group's settings are merged onto disk at once, or stay dirty for deferred merge if busy.
        if let Some(suite) = suite_name_for(this) {
            match defaults_shared::write_through(&suite, values, key, copy) {
                defaults_shared::WriteOutcome::NotGroup => {}
                defaults_shared::WriteOutcome::Written => {
                    with_suite_defaults(&suite, |defaults| defaults.dirty = false);
                    return;
                }
                defaults_shared::WriteOutcome::Deferred => {
                    defaults_changed();
                    return;
                }
            }
        }
        defaults_changed();
    });
    tell_change(this);
}

/// Apple tells of every setting written, even one that stays the same. The lock is free by now:
/// a listener often reads its settings again.
fn tell_change(defaults: Id) {
    notifications::post("NSUserDefaultsDidChangeNotification", defaults, 0);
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

extern "C" fn defaults_init_with_suite(this: Id, _: Sel, suite: Id) -> Id {
    if this == 0 {
        return 0;
    }
    INSTANCE_EXTRA_SUITES.lock().unwrap().remove(&this);
    if suite == 0 {
        INSTANCE_SUITES.lock().unwrap().insert(this, None);
        return this;
    }
    let name = string::get(suite);
    if name.is_empty() {
        INSTANCE_SUITES.lock().unwrap().insert(this, None);
        return this;
    }
    if name == "NSGlobalDomain" || name == bundle_identifier() {
        INSTANCE_SUITES.lock().unwrap().remove(&this);
        return 0;
    }
    INSTANCE_SUITES.lock().unwrap().insert(this, Some(name));
    this
}

extern "C" fn defaults_add_suite(this: Id, _: Sel, suite: Id) {
    if this == 0 || suite == 0 {
        return;
    }
    let name = string::get(suite);
    if name.is_empty() || name == "NSGlobalDomain" || name == bundle_identifier() {
        return;
    }
    let mut table = INSTANCE_EXTRA_SUITES.lock().unwrap();
    let suites = table.entry(this).or_default();
    if !suites.iter().any(|existing| existing == &name) {
        suites.push(name);
    }
}

extern "C" fn defaults_remove_suite(this: Id, _: Sel, suite: Id) {
    if this == 0 || suite == 0 {
        return;
    }
    let name = string::get(suite);
    if let Some(suites) = INSTANCE_EXTRA_SUITES.lock().unwrap().get_mut(&this) {
        suites.retain(|existing| existing != &name);
    }
}

extern "C" fn defaults_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    defaults_get(this, key)
}

extern "C" fn defaults_string_for_key(this: Id, _: Sel, key: Id) -> Id {
    let value = defaults_get(this, key);
    if string::is_string(value) {
        value
    } else if collections::is_number(value) {
        runtime::send(value, "stringValue", &[])
    } else {
        0
    }
}

extern "C" fn defaults_string_array_for_key(this: Id, _: Sel, key: Id) -> Id {
    let value = defaults_get(this, key);
    if !collections::is_array(value) {
        return 0;
    }
    let count = runtime::send(value, "count", &[]);
    for index in 0..count {
        let item = runtime::send(value, "objectAtIndex:", &[index]);
        if !string::is_string(item) {
            return 0;
        }
    }
    value
}

extern "C" fn defaults_typed_object(this: Id, _: Sel, key: Id) -> Id {
    defaults_get(this, key)
}

extern "C" fn defaults_url_for_key(this: Id, _: Sel, key: Id) -> Id {
    let value = defaults_get(this, key);
    if value == 0 {
        return 0;
    }
    if string::is_string(value) {
        let text = string::get(value);
        if text.contains("://") {
            return runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[value]);
        }
        return runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[value]);
    }
    if data::is_data(value) {
        return runtime::send(
            runtime::class_named("NSKeyedUnarchiver"),
            "unarchiveObjectWithData:",
            &[value],
        );
    }
    0
}

extern "C" fn defaults_bool(this: Id, _: Sel, key: Id) -> bool {
    number_of(defaults_get(this, key)) != 0.0
}

extern "C" fn defaults_integer(this: Id, _: Sel, key: Id) -> isize {
    let value = defaults_get(this, key);
    if collections::is_number(value) {
        return collections::number_as_i64(value) as isize;
    }
    if string::is_string(value) {
        return string::get(value)
            .trim()
            .parse()
            .unwrap_or_else(|_| number_of(value) as isize);
    }
    0
}

extern "C" fn defaults_float(this: Id, _: Sel, key: Id) -> f32 {
    number_of(defaults_get(this, key)) as f32
}

extern "C" fn defaults_double(this: Id, _: Sel, key: Id) -> f64 {
    number_of(defaults_get(this, key))
}

extern "C" fn defaults_set_object(this: Id, _: Sel, value: Id, key: Id) {
    defaults_set(this, key, value);
}

extern "C" fn defaults_set_url(this: Id, _: Sel, url: Id, key: Id) {
    if url == 0 {
        defaults_set(this, key, 0);
        return;
    }
    let is_file = runtime::send(url, "isFileURL", &[]) & 0xFF != 0;
    let stored = if is_file {
        runtime::send(url, "path", &[])
    } else {
        runtime::send(
            runtime::class_named("NSKeyedArchiver"),
            "archivedDataWithRootObject:",
            &[url],
        )
    };
    if stored != 0 {
        defaults_set(this, key, stored);
    }
}

extern "C" fn defaults_set_bool(this: Id, _: Sel, value: u8, key: Id) {
    defaults_set(this, key, collections::number_bool(value != 0));
}

extern "C" fn defaults_set_integer(this: Id, _: Sel, value: isize, key: Id) {
    defaults_set(this, key, counted::autorelease(collections::number_int(value as i64)));
}

extern "C" fn defaults_set_float(this: Id, _: Sel, value: f32, key: Id) {
    defaults_set(this, key, counted::autorelease(collections::number_float(value as f64)));
}

extern "C" fn defaults_set_double(this: Id, _: Sel, value: f64, key: Id) {
    defaults_set(this, key, counted::autorelease(collections::number_float(value)));
}

extern "C" fn defaults_remove(this: Id, _: Sel, key: Id) {
    defaults_set(this, key, 0);
}

extern "C" fn defaults_register(this: Id, _: Sel, values: Id) {
    locked_defaults(|| {
        let registered = with_instance_defaults(this, |defaults| defaults.registered);
        runtime::send(registered, "addEntriesFromDictionary:", &[values]);
    });
    tell_change(this);
}

fn write_plist_atomic(values: Id, path: &str) -> bool {
    match plist::from_object(values) {
        Some(value) => {
            super::super::files::save_atomically(std::path::Path::new(path), &plist::to_binary(&value)).is_ok()
        }
        None => false,
    }
}

/// Writes preferences atomically and preserves fractional dates using a binary property list.
extern "C" fn defaults_synchronize(this: Id, _: Sel) -> bool {
    locked_defaults(|| {
        if let Some(suite) = suite_name_for(this) {
            let values = with_suite_defaults(&suite, |defaults| defaults.values);
            let written = write_suite(&suite, values, None);
            if written {
                with_suite_defaults(&suite, |defaults| defaults.dirty = false);
            } else if defaults_shared::is_group(&suite) {
                defaults_changed();
            }
            return written;
        }
        flush_all_defaults(None)
    })
}

fn flush_all_defaults(final_deadline: Option<Instant>) -> bool {
    let values = with_defaults(|defaults| defaults.values);
    let mut all_written = write_plist_atomic(values, &defaults_path());
    if all_written {
        with_defaults(|defaults| defaults.dirty = false);
    }
    let dirty_suites: Vec<(String, Id)> = SUITE_DEFAULTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, defaults)| defaults.dirty)
        .map(|(name, defaults)| (name.clone(), defaults.values))
        .collect();
    for (suite, suite_values) in dirty_suites {
        if write_suite(&suite, suite_values, final_deadline) {
            with_suite_defaults(&suite, |defaults| defaults.dirty = false);
        } else {
            all_written = false;
        }
    }
    if all_written {
        DEFAULTS_CHANGED.store(false, Ordering::SeqCst);
    } else if final_deadline.is_none() && DEFAULTS_CHANGED.load(Ordering::SeqCst) {
        save_later();
    }
    all_written
}

fn write_suite(suite: &str, values: Id, final_deadline: Option<Instant>) -> bool {
    if defaults_shared::is_group(suite) {
        match final_deadline {
            Some(deadline) => defaults_shared::flush_final(suite, values, deadline),
            None => defaults_shared::flush(suite, values),
        }
    } else {
        write_plist_atomic(values, &suite_path(suite))
    }
}

extern "C" fn defaults_dictionary(this: Id, _: Sel) -> Id {
    locked_defaults(|| {
        let (values, registered) = with_instance_defaults(this, |defaults| (defaults.values, defaults.registered));
        let merged = runtime::send(registered, "mutableCopy", &[]);
        for list in [global_domain(), values] {
            runtime::send(merged, "addEntriesFromDictionary:", &[list]);
        }
        merged
    })
}

extern "C" fn defaults_persistent_domain(_this: Id, _: Sel, name: Id) -> Id {
    let domain = string::get(name);
    if domain == bundle_identifier() {
        return locked_defaults(|| {
            let values = with_defaults(|defaults| defaults.values);
            runtime::send(values, "copy", &[])
        });
    }
    if domain == "NSGlobalDomain" {
        return global_domain();
    }
    if domain.is_empty() {
        return 0;
    }
    locked_defaults(|| {
        let values = with_suite_defaults(&domain, |defaults| defaults.values);
        if runtime::send(values, "count", &[]) == 0 {
            0
        } else {
            runtime::send(values, "copy", &[])
        }
    })
}

extern "C" fn defaults_set_persistent_domain(_this: Id, _: Sel, domain: Id, name: Id) {
    let target = string::get(name);
    let copy = runtime::send(domain, "mutableCopy", &[]);
    if target == bundle_identifier() {
        locked_defaults(|| {
            with_defaults(|defaults| {
                defaults.values = copy;
                defaults.dirty = true;
            });
            defaults_changed();
        });
        return;
    }
    if target.is_empty() || target == "NSGlobalDomain" {
        return;
    }
    locked_defaults(|| {
        with_suite_defaults(&target, |defaults| {
            defaults.values = copy;
            defaults.dirty = true;
        });
        if defaults_shared::is_group(&target) {
            defaults_shared::record_replace(&target, copy);
            if defaults_shared::flush(&target, copy) {
                with_suite_defaults(&target, |defaults| defaults.dirty = false);
                return;
            }
        }
        defaults_changed();
    });
}

extern "C" fn defaults_remove_persistent_domain(this: Id, selector: Sel, name: Id) {
    defaults_set_persistent_domain(this, selector, collections::dictionary_from(&[]), name);
}

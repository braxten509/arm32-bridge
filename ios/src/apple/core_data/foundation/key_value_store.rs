//! `NSUbiquitousKeyValueStore`: small values a game keeps in iCloud, here in a file of its own.
//!
//! The file is `Library/Preferences/ubiquitous-kvs.plist`. With iCloud on this phone
//! (`shared::cloud_switch`) a change is written soon by itself, Apple's limits hold, and an app
//! without the entitlement stores nothing; without it a game's `synchronize` writes the file. No
//! other device ever changes it.
//!
//! Used by `super::cloud::register`. Uses `core_data::{collections, data, plist, run_loop, string}`,
//! `super::{bundle, notifications}` and `shared::cloud_switch`.
//!
//! Main parts, in order: the stored values, reading and writing the file, `register`, limits, and
//! the methods.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::{bundle, notifications};
use crate::apple::core_data::{collections, data, plist, run_loop, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{cloud_switch, counted};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader;

/// Apple's limits: keys, the bytes of a key, and the bytes of all the values together.
const MOST_KEYS: usize = 1024;
const MOST_KEY_BYTES: usize = 64;
const MOST_BYTES: usize = 1 << 20;
/// `NSUbiquitousKeyValueStoreQuotaViolationChange`.
const QUOTA_VIOLATION: i64 = 2;

/// A value, and how much of the limit it takes.
type Values = HashMap<String, (plist::Value, usize)>;

static DEFAULT_STORE: OnceLock<Id> = OnceLock::new();
static VALUES: Mutex<Option<Values>> = Mutex::new(None);
/// Whether a write is already on its way.
static WRITE_WAITING: AtomicBool = AtomicBool::new(false);
/// Incremented on every accepted edit; compared against `SAVED_GENERATION` to track unsaved edits.
static DIRTY_GENERATION: AtomicU64 = AtomicU64::new(0);
static SAVED_GENERATION: AtomicU64 = AtomicU64::new(0);

fn file_path() -> Option<PathBuf> {
    if std::env::var_os("IOS_HOME").is_none() && loader::try_loaded().is_none() {
        return None;
    }
    Some(PathBuf::from(bundle::home()).join("Library/Preferences/ubiquitous-kvs.plist"))
}

/// The app may use the store: always without iCloud on this phone, else with its entitlement.
fn usable() -> bool {
    !cloud_switch::on() || cloud_switch::entitlements().key_value
}

fn size_of(value: &plist::Value) -> usize {
    plist::to_binary(value).len()
}

/// The file's values; a damaged file is set aside and the store starts empty.
fn read(path: Option<PathBuf>) -> Values {
    let Some(path) = path else {
        return Values::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Values::new();
    };
    match plist::parse(&bytes) {
        Some(plist::Value::Dict(entries)) => entries
            .into_iter()
            .map(|(key, value)| {
                let size = size_of(&value);
                (key, (value, size))
            })
            .collect(),
        _ => {
            let _ = std::fs::rename(&path, path.with_extension("plist.damaged"));
            Values::new()
        }
    }
}

/// The stored values, read from the file the first time.
fn stored() -> MutexGuard<'static, Option<Values>> {
    let path = file_path();
    let mut guard = VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(read(path));
    }
    guard
}

fn entries() -> Vec<(String, plist::Value)> {
    stored()
        .iter()
        .flatten()
        .map(|(key, (value, _))| (key.clone(), value.clone()))
        .collect()
}

fn has_unsaved() -> bool {
    DIRTY_GENERATION.load(Ordering::Acquire) != SAVED_GENERATION.load(Ordering::Acquire)
}

/// Flushes unsaved iCloud key-value entries to disk when the app moves to the background or shuts down.
pub fn save_changed_key_value_store() {
    if usable() && has_unsaved() {
        write_file();
    }
}

/// Writes the file aside and renames it into place.
fn write_file() -> bool {
    let Some(path) = file_path() else {
        SAVED_GENERATION.store(DIRTY_GENERATION.load(Ordering::Acquire), Ordering::Release);
        return true;
    };
    static WRITING: Mutex<()> = Mutex::new(());
    let _turn = WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let target_generation = DIRTY_GENERATION.load(Ordering::Acquire);
    let bytes = plist::to_binary(&plist::Value::Dict(entries()));
    let written = path
        .parent()
        .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
        && super::super::files::save_atomically(&path, &bytes).is_ok();
    if written {
        SAVED_GENERATION.store(target_generation, Ordering::Release);
    }
    written
}

/// With iCloud on this phone a change is saved without being asked, once for many at a time.
///
/// A failed write leaves the store marked unsaved so the next change, `synchronize`, or app
/// backgrounding tries again without endless immediate retries.
fn write_soon() {
    if cloud_switch::on() && !WRITE_WAITING.swap(true, Ordering::AcqRel) {
        run_loop::post(run_loop::Work::Native(Box::new(|| {
            WRITE_WAITING.store(false, Ordering::Release);
            if has_unsaved() {
                write_file();
            }
        })));
    }
}

pub(super) fn register() {
    let store = define_class("NSUbiquitousKeyValueStore", "NSObject", 8);
    class_methods(store, &[("defaultStore", default_store as usize)]);
    methods(
        store,
        &[
            ("objectForKey:", object_for_key as usize),
            ("setObject:forKey:", set_object as usize),
            ("removeObjectForKey:", remove_object as usize),
            ("stringForKey:", string_for_key as usize),
            ("arrayForKey:", array_for_key as usize),
            ("dictionaryForKey:", dictionary_for_key as usize),
            ("dataForKey:", data_for_key as usize),
            ("longLongForKey:", long_long_for_key as usize),
            ("doubleForKey:", double_for_key as usize),
            ("boolForKey:", bool_for_key as usize),
            ("setString:forKey:", set_object as usize),
            ("setArray:forKey:", set_object as usize),
            ("setDictionary:forKey:", set_object as usize),
            ("setData:forKey:", set_object as usize),
            ("setLongLong:forKey:", set_long_long as usize),
            ("setDouble:forKey:", set_double as usize),
            ("setBool:forKey:", set_bool as usize),
            ("dictionaryRepresentation", dictionary_representation as usize),
            ("synchronize", synchronize as usize),
        ],
    );
}

// ----- Keeping within the limits -----

/// Whether the store has room for this value under this name.
fn fits(values: &Values, name: &str, size: usize) -> bool {
    let others: usize = values
        .iter()
        .filter(|(key, _)| *key != name)
        .map(|(_, (_, size))| size)
        .sum();
    (values.contains_key(name) || values.len() < MOST_KEYS) && others + size <= MOST_BYTES
}

/// Tells the game, on the main thread, that a write went over the quota.
fn tell_over_quota(name: String) {
    let store = DEFAULT_STORE.get().copied().unwrap_or(0);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let keys = counted::autorelease(collections::array_from(&[string::hand_out(&name)]));
        let reason = counted::autorelease(collections::number_int(QUOTA_VIOLATION));
        let info = collections::dictionary_from(&[
            (string::hand_out("NSUbiquitousKeyValueStoreChangeReasonKey"), reason),
            (string::hand_out("NSUbiquitousKeyValueStoreChangedKeysKey"), keys),
        ]);
        let notice = "NSUbiquitousKeyValueStoreDidChangeExternallyNotification";
        notifications::post(notice, store, counted::autorelease(info));
    })));
}

fn value_for(key: Id) -> Option<plist::Value> {
    if key == 0 || !usable() {
        return None;
    }
    let name = string::get(key);
    stored().as_ref()?.get(&name).map(|(value, _)| value.clone())
}

fn put(key: Id, value: Option<plist::Value>) {
    if key == 0 || !usable() {
        return;
    }
    let name = string::get(key);
    let limited = cloud_switch::on();
    if limited && name.len() > MOST_KEY_BYTES {
        return;
    }
    let mut over = false;
    if let Some(values) = stored().as_mut() {
        match value {
            Some(value) => {
                let size = size_of(&value);
                if limited && !fits(values, &name, size) {
                    over = true;
                } else {
                    values.insert(name.clone(), (value, size));
                }
            }
            None => {
                values.remove(&name);
            }
        }
    }
    if over {
        tell_over_quota(name);
    } else {
        DIRTY_GENERATION.fetch_add(1, Ordering::AcqRel);
        write_soon();
    }
}

// ----- The methods -----

extern "C" fn default_store(class: Class, _: Sel) -> Id {
    *DEFAULT_STORE.get_or_init(|| runtime::alloc_instance(class))
}

extern "C" fn object_for_key(_: Id, _: Sel, key: Id) -> Id {
    value_for(key).map_or(0, |value| plist::to_immutable_object(&value))
}

/// What can't be written in a property list is not taken.
extern "C" fn set_object(_: Id, _: Sel, object: Id, key: Id) {
    if object == 0 {
        put(key, None);
    } else if let Some(value) = plist::from_object(object) {
        put(key, Some(value));
    }
}

extern "C" fn remove_object(_: Id, _: Sel, key: Id) {
    put(key, None);
}

extern "C" fn string_for_key(_: Id, _: Sel, key: Id) -> Id {
    match value_for(key) {
        Some(plist::Value::String(text)) => string::hand_out(&text),
        _ => 0,
    }
}

extern "C" fn array_for_key(_: Id, _: Sel, key: Id) -> Id {
    match value_for(key) {
        Some(value @ plist::Value::Array(_)) => plist::to_immutable_object(&value),
        _ => 0,
    }
}

extern "C" fn dictionary_for_key(_: Id, _: Sel, key: Id) -> Id {
    match value_for(key) {
        Some(value @ plist::Value::Dict(_)) => plist::to_immutable_object(&value),
        _ => 0,
    }
}

extern "C" fn data_for_key(_: Id, _: Sel, key: Id) -> Id {
    match value_for(key) {
        Some(plist::Value::Data(bytes)) => counted::autorelease(data::make(&bytes)),
        _ => 0,
    }
}

extern "C" fn long_long_for_key(_: Id, _: Sel, key: Id) -> i64 {
    match value_for(key) {
        Some(plist::Value::Integer(number)) => number,
        Some(plist::Value::Unsigned(number)) => number as i64,
        Some(plist::Value::Real(real)) => real as i64,
        Some(plist::Value::Bool(flag)) => i64::from(flag),
        Some(plist::Value::String(text)) => text.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

extern "C" fn double_for_key(_: Id, _: Sel, key: Id) -> f64 {
    match value_for(key) {
        Some(plist::Value::Real(real)) => real,
        Some(plist::Value::Integer(number)) => number as f64,
        Some(plist::Value::Unsigned(number)) => number as f64,
        Some(plist::Value::Bool(flag)) => f64::from(u8::from(flag)),
        Some(plist::Value::String(text)) => text.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

extern "C" fn bool_for_key(_: Id, _: Sel, key: Id) -> bool {
    match value_for(key) {
        Some(plist::Value::Bool(flag)) => flag,
        Some(plist::Value::Integer(number)) => number != 0,
        Some(plist::Value::Unsigned(number)) => number != 0,
        Some(plist::Value::Real(real)) => real != 0.0,
        Some(plist::Value::String(text)) => matches!(text.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}

extern "C" fn set_long_long(_: Id, _: Sel, value: i64, key: Id) {
    put(key, Some(plist::Value::Integer(value)));
}

extern "C" fn set_double(_: Id, _: Sel, value: f64, key: Id) {
    put(key, Some(plist::Value::Real(value)));
}

extern "C" fn set_bool(_: Id, _: Sel, value: u8, key: Id) {
    put(key, Some(plist::Value::Bool(value != 0)));
}

extern "C" fn dictionary_representation(_: Id, _: Sel) -> Id {
    let entries = if usable() { entries() } else { Vec::new() };
    plist::to_immutable_object(&plist::Value::Dict(entries))
}

extern "C" fn synchronize(_: Id, _: Sel) -> bool {
    usable() && write_file()
}

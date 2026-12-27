//! CoreFoundation `CFPreferences` bridge over `NSUserDefaults` and named preference domains.
//!
//! Used by `super::register` at startup to expose all 15 `CFPreferences*` functions backed by
//! `NSUserDefaults` for the current app plus in-memory suite and third-party domains.
//!
//! Uses `crate::apple::core_data::{collections, foundation, plist, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: domain constants and state tables, `register`, domain helpers, and all
//! 15 `CFPreferences*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, foundation, plist, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const CURRENT_APPLICATION_KEY: &str = "kCFPreferencesCurrentApplication";
const ANY_APPLICATION_KEY: &str = "kCFPreferencesAnyApplication";

fn domain_stores() -> &'static Mutex<HashMap<String, HashMap<String, plist::Value>>> {
    static TABLE: OnceLock<Mutex<HashMap<String, HashMap<String, plist::Value>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn app_suites() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 15 `CFPreferences*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFPreferencesAddSuitePreferencesToApp",
        cf_preferences_add_suite as usize,
    );
    registry.function("CFPreferencesAppSynchronize", cf_preferences_app_synchronize as usize);
    registry.function(
        "CFPreferencesAppValueIsForced",
        cf_preferences_app_value_is_forced as usize,
    );
    registry.function("CFPreferencesCopyAppValue", cf_preferences_copy_app_value as usize);
    registry.function(
        "CFPreferencesCopyApplicationList",
        cf_preferences_copy_application_list as usize,
    );
    registry.function("CFPreferencesCopyKeyList", cf_preferences_copy_key_list as usize);
    registry.function("CFPreferencesCopyMultiple", cf_preferences_copy_multiple as usize);
    registry.function("CFPreferencesCopyValue", cf_preferences_copy_value as usize);
    registry.function(
        "CFPreferencesGetAppBooleanValue",
        cf_preferences_get_app_boolean as usize,
    );
    registry.function(
        "CFPreferencesGetAppIntegerValue",
        cf_preferences_get_app_integer as usize,
    );
    registry.function(
        "CFPreferencesRemoveSuitePreferencesFromApp",
        cf_preferences_remove_suite as usize,
    );
    registry.function("CFPreferencesSetAppValue", cf_preferences_set_app_value as usize);
    registry.function("CFPreferencesSetMultiple", cf_preferences_set_multiple as usize);
    registry.function("CFPreferencesSetValue", cf_preferences_set_value as usize);
    registry.function("CFPreferencesSynchronize", cf_preferences_synchronize as usize);
}

fn is_current_app(application_id: Id) -> bool {
    if application_id == 0 {
        return true;
    }
    let name = string::get(application_id);
    name == CURRENT_APPLICATION_KEY || name == foundation::bundle_identifier()
}

fn standard_defaults() -> Id {
    runtime::send(runtime::class_named("NSUserDefaults"), "standardUserDefaults", &[])
}

fn domain_name(application_id: Id) -> String {
    if is_current_app(application_id) {
        foundation::bundle_identifier()
    } else {
        string::get(application_id)
    }
}

extern "C" fn cf_preferences_add_suite(application_id: Id, suite_id: Id) {
    if suite_id == 0 {
        return;
    }
    let app = domain_name(application_id);
    let suite = string::get(suite_id);
    let mut table = app_suites().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = table.entry(app).or_default();
    if !list.contains(&suite) {
        list.push(suite);
    }
}

extern "C" fn cf_preferences_remove_suite(application_id: Id, suite_id: Id) {
    if suite_id == 0 {
        return;
    }
    let app = domain_name(application_id);
    let suite = string::get(suite_id);
    if let Some(list) = app_suites()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&app)
    {
        list.retain(|entry| entry != &suite);
    }
}

extern "C" fn cf_preferences_app_synchronize(application_id: Id) -> bool {
    if is_current_app(application_id) {
        runtime::send(standard_defaults(), "synchronize", &[]) as u8 != 0
    } else {
        true
    }
}

extern "C" fn cf_preferences_app_value_is_forced(_key: Id, _application_id: Id) -> bool {
    false
}

extern "C" fn cf_preferences_copy_value(key: Id, application_id: Id, _user: Id, _host: Id) -> Id {
    if key == 0 {
        return 0;
    }
    if is_current_app(application_id) {
        let value = runtime::send(standard_defaults(), "objectForKey:", &[key]);
        if value != 0 {
            counted::retain(value);
            return value;
        }
    }
    let domain = domain_name(application_id);
    let key_name = string::get(key);
    domain_stores()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&domain)
        .and_then(|map| map.get(&key_name))
        .map_or(0, plist::to_immutable_object)
}

extern "C" fn cf_preferences_copy_app_value(key: Id, application_id: Id) -> Id {
    let direct = cf_preferences_copy_value(key, application_id, 0, 0);
    if direct != 0 {
        return direct;
    }
    let app = domain_name(application_id);
    let suites = app_suites()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&app)
        .cloned()
        .unwrap_or_default();
    let key_name = string::get(key);
    let stores = domain_stores().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for suite in suites {
        if let Some(value) = stores.get(&suite).and_then(|map| map.get(&key_name)) {
            return plist::to_immutable_object(value);
        }
    }
    let shared = stores
        .get(ANY_APPLICATION_KEY)
        .and_then(|map| map.get(&key_name))
        .map_or(0, plist::to_immutable_object);
    drop(stores);
    match shared {
        0 => counted::retain(foundation::global_setting(key)),
        found => found,
    }
}

extern "C" fn cf_preferences_copy_application_list(_user: Id, _host: Id) -> Id {
    let mut names = vec![foundation::bundle_identifier()];
    for domain in domain_stores()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keys()
    {
        if !names.contains(domain) {
            names.push(domain.clone());
        }
    }
    let list: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    collections::array_from(&list)
}

extern "C" fn cf_preferences_copy_key_list(application_id: Id, _user: Id, _host: Id) -> Id {
    if is_current_app(application_id) {
        let dict = runtime::send(standard_defaults(), "dictionaryRepresentation", &[]);
        let keys: Vec<Id> = collections::dictionary_pairs(dict)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        return collections::array_from(&keys);
    }
    let domain = domain_name(application_id);
    let keys: Vec<Id> = domain_stores()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&domain)
        .map(|map| map.keys().map(|key| string::hand_out(key)).collect())
        .unwrap_or_default();
    collections::array_from(&keys)
}

extern "C" fn cf_preferences_copy_multiple(keys_to_fetch: Id, application_id: Id, user: Id, host: Id) -> Id {
    let keys = if keys_to_fetch == 0 {
        collections::array_items(cf_preferences_copy_key_list(application_id, user, host))
    } else {
        collections::array_items(keys_to_fetch)
    };
    let mut pairs = Vec::new();
    for key in keys {
        let value = cf_preferences_copy_value(key, application_id, user, host);
        if value != 0 {
            pairs.push((key, value));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_preferences_get_app_boolean(key: Id, application_id: Id, valid_out: *mut bool) -> bool {
    let value = cf_preferences_copy_app_value(key, application_id);
    let (result, valid) = if value != 0 && collections::is_number(value) {
        (collections::number_as_i64(value) != 0, true)
    } else {
        (false, false)
    };
    if !valid_out.is_null() {
        unsafe { *valid_out = valid };
    }
    result
}

extern "C" fn cf_preferences_get_app_integer(key: Id, application_id: Id, valid_out: *mut bool) -> isize {
    let value = cf_preferences_copy_app_value(key, application_id);
    let (result, valid) = if value != 0 && collections::is_number(value) && !collections::number_is_bool(value) {
        (collections::number_as_i64(value) as isize, true)
    } else {
        (0, false)
    };
    if !valid_out.is_null() {
        unsafe { *valid_out = valid };
    }
    result
}

extern "C" fn cf_preferences_set_value(key: Id, value: Id, application_id: Id, _user: Id, _host: Id) {
    if key == 0 {
        return;
    }
    if is_current_app(application_id) {
        if value == 0 {
            runtime::send(standard_defaults(), "removeObjectForKey:", &[key]);
        } else {
            runtime::send(standard_defaults(), "setObject:forKey:", &[value, key]);
        }
        return;
    }
    let domain = domain_name(application_id);
    let key_name = string::get(key);
    let mut stores = domain_stores().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = stores.entry(domain).or_default();
    if value == 0 {
        map.remove(&key_name);
    } else if let Some(converted) = plist::from_object(value) {
        map.insert(key_name, converted);
    }
}

extern "C" fn cf_preferences_set_app_value(key: Id, value: Id, application_id: Id) {
    cf_preferences_set_value(key, value, application_id, 0, 0);
}

extern "C" fn cf_preferences_set_multiple(keys_to_set: Id, keys_to_remove: Id, application_id: Id, user: Id, host: Id) {
    for (key, value) in collections::dictionary_pairs(keys_to_set) {
        cf_preferences_set_value(key, value, application_id, user, host);
    }
    for key in collections::array_items(keys_to_remove) {
        cf_preferences_set_value(key, 0, application_id, user, host);
    }
}

extern "C" fn cf_preferences_synchronize(application_id: Id, _user: Id, _host: Id) -> bool {
    cf_preferences_app_synchronize(application_id)
}

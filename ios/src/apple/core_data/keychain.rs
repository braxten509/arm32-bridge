//! Apple keychain item storage plus CoreFoundation type-ID and retain/release entry points.
//!
//! Used by `crate::apple::register` at startup so games can store and query passwords or public
//! keys in `Library/keychain.plist` and inspect or retain/release toll-free bridged CF objects.
//!
//! Uses `super::{collections, data, foundation, plist, security, string}`,
//! `crate::apple::media::core_video`, `crate::apple::shared::counted`, `crate::apple_objects`,
//! `crate::apple::drawing::drawing`, and `crate::loader::symbols`.
//!
//! Main parts, in order: status/key/type-ID constants and types, `register`, keychain file and
//! query helpers, `SecItem*` C entry points, CoreFoundation type-ID/memory functions, and tests.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use super::{collections, data, foundation, plist, security, string};
use crate::apple::graphics::drawing;
use crate::apple::media::core_video;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{lock, Id};
use crate::loader::symbols::{leak, Registry};

const SUCCESS: i32 = 0;
const NOT_FOUND: i32 = -25300;
const DUPLICATE: i32 = -25299;
const BAD_PARAMETER: i32 = -50;
const IO_ERROR: i32 = -36;

/// Internal row identifier saved with each item so persistent references stay stable across updates.
const ROW_KEY: &str = "gb_row";
/// Internal access-control flags saved alongside `pdmn` when `kSecAttrAccessControl` is used.
const ACCESS_CONTROL_FLAGS_KEY: &str = "gb_accc_flags";

const CONTROL_KEYS: &[&str] = &[
    "r_Data",
    "r_Attributes",
    "r_Ref",
    "r_PersistentRef",
    "m_Limit",
    "v_Data",
    "v_PersistentRef",
    "nleg",
];

/// Whether a key says how to search or answer, so that it is no part of an item.
///
/// Every `kSecUse…` key starts with `u_`, such as the "show no password box" that a much used storage library
/// adds before it saves.
fn is_control(key: &str) -> bool {
    CONTROL_KEYS.contains(&key) || key.starts_with("u_")
}

// CoreFoundation runtime type IDs returned by `CFGetTypeID` and `CF*GetTypeID`.
const TYPE_STRING: usize = 7;
const TYPE_DICTIONARY: usize = 18;
const TYPE_ARRAY: usize = 19;
const TYPE_DATA: usize = 20;
const TYPE_BOOLEAN: usize = 21;
const TYPE_NUMBER: usize = 22;

static LOCK: Mutex<()> = Mutex::new(());

type Item = Vec<(String, plist::Value)>;

/// Registers `SecItem*` functions, `kSec*` string constants, and CoreFoundation type/memory calls.
pub fn register(registry: &mut Registry) {
    registry.function("SecItemCopyMatching", copy_matching as usize);
    registry.function("SecItemAdd", add as usize);
    registry.function("SecItemUpdate", update as usize);
    registry.function("SecItemDelete", delete as usize);
    for (name, value) in [
        ("kSecClass", "class"),
        ("kSecClassGenericPassword", "genp"),
        ("kSecClassInternetPassword", "inet"),
        ("kSecAttrService", "svce"),
        ("kSecAttrAccount", "acct"),
        ("kSecAttrAccessGroup", "agrp"),
        ("kSecAttrAccessControl", "accc"),
        ("kSecAttrSynchronizable", "sync"),
        ("kSecAttrSynchronizableAny", "syna"),
        ("kSecUseDataProtectionKeychain", "nleg"),
        ("kSecAttrServer", "srvr"),
        ("kSecAttrSecurityDomain", "sdmn"),
        ("kSecAttrProtocol", "ptcl"),
        ("kSecAttrAuthenticationType", "atyp"),
        ("kSecAttrPort", "port"),
        ("kSecAttrPath", "path"),
        ("kSecAttrAccessible", "pdmn"),
        ("kSecAttrAccessibleWhenUnlocked", "ak"),
        ("kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly", "akpu"),
        ("kSecAttrAccessibleAfterFirstUnlock", "ck"),
        ("kSecAttrAccessibleAlways", "dk"),
        ("kSecAttrGeneric", "gena"),
        ("kSecAttrLabel", "labl"),
        ("kSecAttrDescription", "desc"),
        ("kSecAttrComment", "icmt"),
        ("kSecValueData", "v_Data"),
        ("kSecValuePersistentRef", "v_PersistentRef"),
        ("kSecReturnData", "r_Data"),
        ("kSecReturnAttributes", "r_Attributes"),
        ("kSecReturnPersistentRef", "r_PersistentRef"),
        ("kSecMatchLimit", "m_Limit"),
        ("kSecMatchLimitOne", "m_LimitOne"),
        ("kSecMatchLimitAll", "m_LimitAll"),
        ("kSecTrustInfoExtendedValidationKey", "ExtendedValidation"),
        ("kSecClassKey", "keys"),
        ("kSecAttrKeyClass", "kcls"),
        ("kSecAttrKeyClassPublic", "0"),
        ("kSecAttrKeyClassPrivate", "1"),
        ("kSecAttrApplicationLabel", "klbl"),
        ("kSecAttrApplicationTag", "atag"),
        ("kSecAttrKeyType", "type"),
        ("kSecAttrKeyTypeRSA", "42"),
        ("kSecAttrKeySizeInBits", "bsiz"),
        ("kSecReturnRef", "r_Ref"),
    ] {
        registry.data(name, leak(string::make(value)));
    }
    registry.function("CFGetTypeID", get_type_id as usize);
    registry.function("CFDataGetTypeID", data_type_id as usize);
    registry.function("CFStringGetTypeID", string_type_id as usize);
    registry.function("CFDictionaryGetTypeID", dictionary_type_id as usize);
    registry.function("CFArrayGetTypeID", array_type_id as usize);
    registry.function("CFNumberGetTypeID", number_type_id as usize);
    registry.function("CFBooleanGetTypeID", boolean_type_id as usize);
    registry.function("CFRetain", cf_retain as usize);
    registry.function("CFRelease", cf_release as usize);
}

fn keychain_path() -> String {
    format!("{}/Library/keychain.plist", foundation::home())
}

/// Reads stored keychain items from disk.
///
/// A missing file yields an empty keychain; an unreadable or corrupt file returns `IO_ERROR`
/// so callers never overwrite damaged data.
fn load() -> Result<Vec<Item>, i32> {
    let path = keychain_path();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            crate::log!("keychain: can't read {path}: {error}; leaving it untouched");
            return Err(IO_ERROR);
        }
    };
    match plist::parse(&bytes) {
        Some(plist::Value::Array(items)) => Ok(items
            .into_iter()
            .filter_map(|value| match value {
                plist::Value::Dict(entries) => Some(entries),
                _ => None,
            })
            .collect()),
        _ => {
            crate::log!("keychain: {path} is damaged; leaving it untouched");
            Err(IO_ERROR)
        }
    }
}

/// Attributes that distinguish two keychain items (Apple's primary keys per item class).
fn identity_keys(class: &str) -> &'static [&'static str] {
    match class {
        "inet" => &[
            "class", "acct", "sdmn", "srvr", "ptcl", "atyp", "port", "path", "agrp", "sync",
        ],
        "keys" => &["class", "kcls", "klbl", "atag", "type", "bsiz", "esiz", "agrp", "sync"],
        _ => &["class", "acct", "svce", "agrp", "sync"],
    }
}

fn item_class(item: &Item) -> String {
    match item.iter().find(|(key, _)| key == "class").map(|(_, value)| value) {
        Some(plist::Value::String(class)) => class.clone(),
        _ => String::new(),
    }
}

fn identity(item: &Item) -> Vec<(String, String)> {
    let class = item_class(item);
    identity_keys(&class)
        .iter()
        .map(|key| {
            let value = item
                .iter()
                .find(|(entry_key, _)| entry_key == key)
                .map(|(_, entry_value)| format!("{entry_value:?}"))
                .unwrap_or_default();
            (key.to_string(), value)
        })
        .collect()
}

fn save(items: &[Item]) -> bool {
    let value = plist::Value::Array(items.iter().cloned().map(plist::Value::Dict).collect());
    let path = keychain_path();
    let temporary = format!("{path}.part");
    std::fs::write(&temporary, plist::to_xml(&value))
        .and_then(|_| std::fs::rename(&temporary, &path))
        .is_ok()
}

fn query_pairs(query: Id) -> Vec<(String, Id)> {
    collections::dictionary_pairs(query)
        .into_iter()
        .map(|(key, value)| (string::get(key), value))
        .collect()
}

fn truthy(value: Id) -> bool {
    value != 0 && collections::is_number(value) && collections::number_as_f64(value) != 0.0
}

fn same_value(stored: &plist::Value, wanted: Id) -> bool {
    match plist::from_object(wanted) {
        Some(converted) => format!("{stored:?}") == format!("{converted:?}"),
        None => false,
    }
}

fn matches(item: &Item, query: &[(String, Id)]) -> bool {
    let by_reference = query
        .iter()
        .filter(|(key, _)| key == "v_PersistentRef")
        .all(|(_, wanted)| data::is_data(*wanted) && data::bytes(*wanted) == persistent_reference(item));
    by_reference
        && query.iter().filter(|(key, _)| !is_control(key)).all(|(key, wanted)| {
            if key == "sync" && string::is_string(*wanted) && string::get(*wanted) == "syna" {
                return true;
            }
            if key == "accc" {
                return security::access_control::matches_item(item, ACCESS_CONTROL_FLAGS_KEY, *wanted);
            }
            item.iter()
                .any(|(entry_key, entry_value)| entry_key == key && same_value(entry_value, *wanted))
        })
}

/// Builds an item's `kSecValuePersistentRef` token from its saved row number.
///
/// Legacy items saved before row numbering fall back to hashing all non-secret attributes.
fn persistent_reference(item: &Item) -> Vec<u8> {
    let mut bytes = b"gbkc".to_vec();
    match item.iter().find(|(key, _)| key == ROW_KEY) {
        Some((_, row)) => bytes.extend_from_slice(format!("{row:?}").as_bytes()),
        None => {
            for (key, value) in item.iter().filter(|(key, _)| key != "v_Data") {
                bytes.extend_from_slice(format!("{key}={value:?}\0").as_bytes());
            }
        }
    }
    bytes
}

/// Allocates a strictly monotonic row number that is never reused after deletion.
///
/// Advances past every saved row, every number issued in this process, and the microsecond clock
/// so a deleted item's persistent reference never resolves to a later entry.
fn next_row(items: &[Item]) -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let rows = items
        .iter()
        .filter_map(|item| match item.iter().find(|(key, _)| key == ROW_KEY) {
            Some((_, plist::Value::Integer(row))) => Some(*row),
            _ => None,
        });
    let saved = rows.max().unwrap_or(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_micros() as i64);
    let mut row = 0;
    let _ = LAST.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| {
        row = (last + 1).max(saved + 1).max(now);
        Some(row)
    });
    row
}

/// Builds a `SecKeyRef` from a `kSecClassKey` item's stored key bytes, if applicable.
fn key_reference(item: &Item) -> Id {
    let text_attribute = |name: &str| match item.iter().find(|(key, _)| key == name).map(|(_, value)| value) {
        Some(plist::Value::String(text)) => Some(text.as_str()),
        _ => None,
    };
    match item.iter().find(|(key, _)| key == "v_Data").map(|(_, value)| value) {
        Some(plist::Value::Data(bytes)) if item_class(item) == "keys" => {
            security::keys::key_object_from_bytes(bytes, text_attribute("type"), text_attribute("kcls")).unwrap_or(0)
        }
        _ => 0,
    }
}

fn result_for(item: &Item, query: &[(String, Id)]) -> Id {
    let get = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| *value)
            .unwrap_or(0)
    };
    let want_data = truthy(get("r_Data"));
    let want_attributes = truthy(get("r_Attributes"));
    let want_persistent = truthy(get("r_PersistentRef"));
    let want_reference = truthy(get("r_Ref"));
    let kinds = [want_data, want_attributes, want_persistent, want_reference]
        .iter()
        .filter(|&&wanted| wanted)
        .count();
    if want_reference && kinds == 1 {
        return key_reference(item);
    }
    let stored_data = || match item.iter().find(|(key, _)| key == "v_Data").map(|(_, value)| value) {
        Some(plist::Value::Data(bytes)) => data::make(bytes),
        _ => data::make(&[]),
    };
    if want_persistent && kinds == 1 {
        return data::make(&persistent_reference(item));
    }
    // More than one return kind requested: return a dictionary combining them.
    if want_attributes || kinds > 1 {
        let mut entries: Vec<(String, plist::Value)> = if want_attributes {
            item.iter()
                .filter(|(key, _)| key != "v_Data" && key != ROW_KEY && key != ACCESS_CONTROL_FLAGS_KEY)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if want_data {
            if let Some(entry) = item.iter().find(|(key, _)| key == "v_Data") {
                entries.push(entry.clone());
            }
        }
        if want_persistent {
            entries.push(("v_PersistentRef".into(), plist::Value::Data(persistent_reference(item))));
        }
        let dictionary = plist::to_object(&plist::Value::Dict(entries));
        let key = if want_reference { key_reference(item) } else { 0 };
        let access_control = if want_attributes {
            security::access_control::from_item(item, ACCESS_CONTROL_FLAGS_KEY)
        } else {
            0
        };
        if key == 0 && access_control == 0 {
            return dictionary;
        }
        let mut pairs = collections::dictionary_pairs(dictionary);
        if key != 0 {
            pairs.push((string::make("v_Ref"), key));
        }
        if access_control != 0 {
            pairs.push((string::make("accc"), access_control));
        }
        let combined = collections::dictionary_from(&pairs);
        if key != 0 {
            counted::release(key);
        }
        if access_control != 0 {
            counted::release(access_control);
        }
        return combined;
    }
    if want_data {
        return stored_data();
    }
    0
}

extern "C" fn copy_matching(query: Id, result: *mut Id) -> i32 {
    let _guard = LOCK.lock().unwrap();
    let query = query_pairs(query);
    let all = query
        .iter()
        .any(|(key, value)| key == "m_Limit" && string::get(*value) == "m_LimitAll");
    let items = match load() {
        Ok(items) => items,
        Err(code) => return code,
    };
    let found: Vec<Item> = items.into_iter().filter(|item| matches(item, &query)).collect();
    if found.is_empty() {
        return NOT_FOUND;
    }
    if !result.is_null() {
        let value = if all {
            let list: Vec<Id> = found.iter().map(|item| result_for(item, &query)).collect();
            let array = collections::array_from(&list);
            // The array retains each element now; drop our temporary ownership.
            list.iter().for_each(|&item| counted::release(item));
            array
        } else {
            result_for(&found[0], &query)
        };
        unsafe { *result = value };
    }
    SUCCESS
}

fn item_from(attributes: &[(String, Id)]) -> Result<Item, i32> {
    let has_access_control = attributes.iter().any(|(key, _)| key == "accc");
    let has_accessible = attributes.iter().any(|(key, _)| key == "pdmn");
    if has_access_control && has_accessible {
        return Err(BAD_PARAMETER);
    }
    let mut item = Vec::new();
    for (key, value) in attributes {
        if is_control(key) && key != "v_Data" {
            continue;
        }
        if key == "accc" {
            let Some((protection, flags)) = security::access_control::access_control_parts(*value) else {
                return Err(BAD_PARAMETER);
            };
            item.push(("pdmn".into(), plist::Value::String(protection)));
            item.push((ACCESS_CONTROL_FLAGS_KEY.into(), plist::Value::Integer(flags as i64)));
            continue;
        }
        if let Some(converted) = plist::from_object(*value) {
            item.push((key.clone(), converted));
        }
    }
    Ok(item)
}

extern "C" fn add(attributes: Id, result: *mut Id) -> i32 {
    let _guard = LOCK.lock().unwrap();
    let attributes = query_pairs(attributes);
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return code,
    };
    let mut new_item = match item_from(&attributes) {
        Ok(item) => item,
        Err(code) => return code,
    };
    let new_identity = identity(&new_item);
    if items.iter().any(|item| identity(item) == new_identity) {
        return DUPLICATE;
    }
    new_item.push((ROW_KEY.into(), plist::Value::Integer(next_row(&items))));
    if !result.is_null() {
        // Return whichever representation was requested (key reference, persistent reference, etc.).
        unsafe { *result = result_for(&new_item, &attributes) };
    }
    items.push(new_item);
    if save(&items) {
        SUCCESS
    } else {
        BAD_PARAMETER
    }
}

extern "C" fn update(query: Id, changes: Id) -> i32 {
    let _guard = LOCK.lock().unwrap();
    let query = query_pairs(query);
    let changes = match item_from(&query_pairs(changes)) {
        Ok(item) => item,
        Err(code) => return code,
    };
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return code,
    };
    let mut found = false;
    for item in items.iter_mut().filter(|item| matches(item, &query)) {
        found = true;
        for (key, value) in &changes {
            match item.iter_mut().find(|(entry_key, _)| entry_key == key) {
                Some(entry) => entry.1 = value.clone(),
                None => item.push((key.clone(), value.clone())),
            }
        }
    }
    if !found {
        return NOT_FOUND;
    }
    // An update may not make two items share the same primary identity.
    let identities: Vec<_> = items.iter().map(identity).collect();
    if (1..identities.len()).any(|i| identities[..i].contains(&identities[i])) {
        return DUPLICATE;
    }
    if save(&items) {
        SUCCESS
    } else {
        BAD_PARAMETER
    }
}

extern "C" fn delete(query: Id) -> i32 {
    let _guard = LOCK.lock().unwrap();
    let query = query_pairs(query);
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return code,
    };
    let before = items.len();
    items.retain(|item| !matches(item, &query));
    if items.len() == before {
        return NOT_FOUND;
    }
    if save(&items) {
        SUCCESS
    } else {
        BAD_PARAMETER
    }
}

// ----- Core Foundation type functions -----

extern "C" fn get_type_id(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    if string::is_string(object) {
        TYPE_STRING
    } else if collections::is_dictionary(object) {
        TYPE_DICTIONARY
    } else if collections::is_array(object) {
        TYPE_ARRAY
    } else if data::is_data(object) {
        TYPE_DATA
    } else if collections::is_number(object) {
        if collections::number_is_bool(object) {
            TYPE_BOOLEAN
        } else {
            TYPE_NUMBER
        }
    } else if let Some(type_id) = crate::apple::shared::type_ids::type_id_of(object) {
        type_id
    } else {
        let runtime_state = lock();
        let class = runtime_state.class_of(object);
        crate::log!("CFGetTypeID of a {}: not known", runtime_state.class_name(class));
        0
    }
}

extern "C" fn data_type_id() -> usize {
    TYPE_DATA
}

extern "C" fn string_type_id() -> usize {
    TYPE_STRING
}

extern "C" fn dictionary_type_id() -> usize {
    TYPE_DICTIONARY
}

extern "C" fn array_type_id() -> usize {
    TYPE_ARRAY
}

extern "C" fn number_type_id() -> usize {
    TYPE_NUMBER
}

extern "C" fn boolean_type_id() -> usize {
    TYPE_BOOLEAN
}

extern "C" fn cf_retain(object: Id) -> Id {
    // Data providers keep their own reference count: CFRetain retains them directly.
    if !drawing::cf_retain_provider(object) {
        core_video::retained(object);
        counted::retain(object);
    }
    object
}

extern "C" fn cf_release(object: Id) {
    // A data provider's release callback runs when its final reference drops.
    if !drawing::cf_release_provider(object) {
        core_video::released(object);
        counted::release_for_game(object);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kSecReturnPersistentRef` returns data identifying the item for `kSecValuePersistentRef`.
    #[test]
    fn persistent_reference_finds_its_item_again() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(crate::loader::run::setup);
        let item = |account: &str| -> Item {
            vec![
                ("class".into(), plist::Value::String("genp".into())),
                ("acct".into(), plist::Value::String(account.into())),
                ("svce".into(), plist::Value::String("game".into())),
                ("v_Data".into(), plist::Value::Data(b"secret".to_vec())),
            ]
        };
        let (mine, other) = (item("me"), item("you"));
        let reference = result_for(&mine, &[("r_PersistentRef".into(), collections::number_bool(true))]);
        assert!(reference != 0 && data::is_data(reference) && !data::bytes(reference).is_empty());
        let query = [("v_PersistentRef".to_string(), reference)];
        assert!(matches(&mine, &query));
        assert!(!matches(&other, &query));
        // Requested alongside attributes, the persistent reference appears inside the dictionary.
        let attributes = result_for(
            &mine,
            &[
                ("r_PersistentRef".into(), collections::number_bool(true)),
                ("r_Attributes".into(), collections::number_bool(true)),
            ],
        );
        let found = collections::dictionary_named(attributes, "v_PersistentRef");
        assert_eq!(data::bytes(found), data::bytes(reference));

        // Distinct labels or distinct row numbers produce distinct persistent references.
        let labelled = |label: &str| -> Item {
            vec![
                ("class".into(), plist::Value::String("genp".into())),
                ("labl".into(), plist::Value::String(label.into())),
            ]
        };
        let persistent_bytes = |item: &Item| {
            data::bytes(result_for(
                item,
                &[("r_PersistentRef".into(), collections::number_bool(true))],
            ))
        };
        assert_ne!(persistent_bytes(&labelled("a")), persistent_bytes(&labelled("b")));
        let numbered = |row: i64| -> Item {
            let mut item = labelled("a");
            item.push((ROW_KEY.into(), plist::Value::Integer(row)));
            item
        };
        assert_ne!(persistent_bytes(&numbered(1)), persistent_bytes(&numbered(2)));
        let attributes = result_for(&numbered(1), &[("r_Attributes".into(), collections::number_bool(true))]);
        assert_eq!(
            collections::dictionary_named(attributes, ROW_KEY),
            0,
            "the row number is ours, not an attribute"
        );
        // A row number is never reused after deletion so old references cannot match new items.
        let first = next_row(&[]);
        assert!(next_row(&[]) > first, "the deleted item's number stays unused");
        assert!(next_row(&[numbered(i64::MAX / 2)]) > i64::MAX / 2);
        // Requesting both reference and persistent reference returns a dictionary.
        let both = result_for(
            &mine,
            &[
                ("r_Ref".into(), collections::number_bool(true)),
                ("r_PersistentRef".into(), collections::number_bool(true)),
            ],
        );
        assert!(collections::is_dictionary(both));
        assert_eq!(
            data::bytes(collections::dictionary_named(both, "v_PersistentRef")),
            data::bytes(reference)
        );
    }
}

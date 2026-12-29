//! Apple keychain item storage plus CoreFoundation type-ID and retain/release entry points.
//!
//! Used by `crate::apple::register` at startup so games can store and query passwords or keys
//! (see `super::keychain_keys`) and inspect or retain/release toll-free bridged CF objects. The items
//! are read and written by `super::keychain_file`; those behind an access control are locked and opened
//! by `super::keychain_sealed`, and `super::keychain_changes` adds, updates and deletes them.
//!
//! The keychain's lock is never held while the owner is being asked: a call opens what it needs, then
//! looks at the items again. The same holds for the lock that keeps the maker's other apps from changing a
//! shared group meanwhile (`keychain_file::hold`). A call that names a group which is not the app's answers
//! `errSecMissingEntitlement`.
//!
//! Uses `super::{collections, data, keychain_changes, keychain_file, keychain_keys, keychain_sealed, plist,
//! security, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects`, `crate::doors` (pictures and films), and `crate::loader::symbols`.
//!
//! Main parts, in order: status/key/type-ID constants, `register`, query helpers, reading
//! (`SecItemCopyMatching`), CoreFoundation type-ID/memory functions, and tests.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use super::keychain_changes::{add, delete, update};
use super::keychain_file::{foreign, hold, load, save, wipe_value, Item, Items};
use super::security::access_control::{self, ACCESS_CONTROL_FLAGS_KEY};
use super::{collections, data, keychain_keys, keychain_sealed, plist, string};
use crate::apple::shared::{counted, user_check};
use crate::apple_objects::runtime::{lock, Id};
use crate::doors::base as doors;
use crate::loader::symbols::{leak, Registry};

pub(super) const SUCCESS: i32 = 0;
pub(super) const NOT_FOUND: i32 = -25300;
pub(super) const DUPLICATE: i32 = -25299;
pub(super) const BAD_PARAMETER: i32 = -50;
pub(super) const AUTH_FAILED: i32 = -25293;
pub(super) const MISSING_ENTITLEMENT: i32 = -34018;
/// How often a call starts over because an item changed while its owner was being asked.
pub(super) const MOST_TRIES: usize = 3;

/// Internal row identifier saved with each item so persistent references stay stable across updates.
pub(super) const ROW_KEY: &str = "gb_row";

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
pub(super) fn is_control(key: &str) -> bool {
    CONTROL_KEYS.contains(&key) || key.starts_with("u_")
}

// CoreFoundation runtime type IDs returned by `CFGetTypeID` and `CF*GetTypeID`.
const TYPE_STRING: usize = 7;
const TYPE_DICTIONARY: usize = 18;
const TYPE_ARRAY: usize = 19;
const TYPE_DATA: usize = 20;
const TYPE_BOOLEAN: usize = 21;
const TYPE_NUMBER: usize = 22;

pub(super) static LOCK: Mutex<()> = Mutex::new(());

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

pub(super) fn identity(item: &Item) -> Vec<(String, String)> {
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

pub(super) fn query_pairs(query: Id) -> Vec<(String, Id)> {
    collections::dictionary_pairs(query)
        .into_iter()
        .map(|(key, value)| (string::get(key), value))
        .collect()
}

fn truthy(value: Id) -> bool {
    value != 0 && collections::is_number(value) && collections::number_as_f64(value) != 0.0
}

fn same_value(stored: &plist::Value, wanted: Id) -> bool {
    match (stored, plist::from_object(wanted)) {
        // Data is compared as it is: written out as text it would leave a copy of a secret.
        (plist::Value::Data(stored), Some(mut converted)) => {
            let same = matches!(&converted, plist::Value::Data(wanted) if wanted == stored);
            wipe_value(&mut converted);
            same
        }
        (_, Some(converted)) => format!("{stored:?}") == format!("{converted:?}"),
        (_, None) => false,
    }
}

pub(super) fn matches(item: &Item, query: &[(String, Id)]) -> bool {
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
                return access_control::matches_item(item, *wanted);
            }
            if key == "v_Ref" {
                return keychain_keys::matches_reference(item, *wanted);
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
            let secret = |key: &str| key == "v_Data" || key == keychain_sealed::SEALED_KEY;
            for (key, value) in item.iter().filter(|(key, _)| !secret(key)) {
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
pub(super) fn next_row(items: &[Item]) -> i64 {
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

pub(super) fn result_for(item: &Item, query: &[(String, Id)]) -> Id {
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
        return keychain_keys::key_reference(item);
    }
    if want_persistent && kinds == 1 {
        return data::make(&persistent_reference(item));
    }
    // More than one return kind requested: return a dictionary combining them.
    if want_attributes || kinds > 1 {
        let mut entries: Vec<(String, plist::Value)> = if want_attributes {
            item.iter()
                .filter(|(key, _)| {
                    let ours = [ROW_KEY, ACCESS_CONTROL_FLAGS_KEY, keychain_sealed::SEALED_KEY];
                    key != "v_Data" && !ours.contains(&key.as_str())
                })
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
        let mut objects = Vec::new();
        if want_reference {
            let key = keychain_keys::key_reference(item);
            if key != 0 {
                objects.push((string::make("v_Ref"), key));
            }
        }
        if want_attributes {
            let control = access_control::from_item(item);
            if control != 0 {
                objects.push((string::make("accc"), control));
            }
        }
        return keychain_keys::dictionary_of(entries, objects);
    }
    if want_data {
        return keychain_keys::stored_data(item);
    }
    0
}

/// Whether what a query asks back about an opened item can be given: its bytes and its key.
pub(super) fn may_answer(item: &Item, query: &[(String, Id)]) -> Result<(), i32> {
    if asks(query, "r_Data") {
        keychain_keys::may_give_data(item)?;
    }
    if asks(query, "r_Ref") {
        keychain_keys::may_give_reference(item)?;
    }
    Ok(())
}

fn asks(query: &[(String, Id)], name: &str) -> bool {
    query.iter().any(|(key, value)| key == name && truthy(*value))
}

/// The items a query finds, at most `limit`, copied so that the lock is given up.
pub(super) fn find(query: &[(String, Id)], limit: usize) -> Result<Items, i32> {
    let _guard = LOCK.lock().unwrap();
    // The groups' files and the app's own are read as of one moment.
    let _held = hold()?;
    // `kSecUseAuthenticationUISkip` leaves out what would have to ask the owner.
    let skips = query
        .iter()
        .any(|(key, value)| key == "u_AuthUI" && string::get(*value) == "u_AuthUIS");
    let found = load()?
        .iter()
        .filter(|item| matches(item, query) && !(skips && keychain_keys::asks_owner(item)))
        .take(limit)
        .cloned()
        .collect();
    Ok(Items(found))
}

/// Whether every one of these items is still in the keychain as it was.
fn are_unchanged(seen: &[Item], items: &[Item]) -> bool {
    seen.iter()
        .all(|seen| items.iter().any(|item| keychain_keys::is_same_item(item, seen)))
}

/// Seals the items that were saved before there was sealing, where the phone can.
pub(super) fn seal_older(items: &mut [Item]) {
    for item in items.iter_mut() {
        // What can't be sealed now stays as it was: a saved item is not lost.
        let _ = keychain_sealed::seal(item);
    }
}

extern "C" fn copy_matching(query: Id, result: *mut Id) -> i32 {
    let query = query_pairs(query);
    if foreign(&query) {
        return MISSING_ENTITLEMENT;
    }
    user_check::with_asking(keychain_keys::asking(&query), || {
        (0..MOST_TRIES)
            .find_map(|_| copy_once(&query, result))
            .unwrap_or(AUTH_FAILED)
    })
}

/// How many items a query wants at most (`kSecMatchLimit`): one, all or a number, and one when it says nothing.
fn most_wanted(query: &[(String, Id)]) -> usize {
    let limit = query
        .iter()
        .find(|(key, _)| key == "m_Limit")
        .map_or(0, |(_, value)| *value);
    if collections::is_number(limit) {
        // Apple's own "no limit" is a negative number.
        usize::try_from(collections::number_as_i64(limit)).unwrap_or(usize::MAX)
    } else if string::is_string(limit) && string::get(limit) == "m_LimitAll" {
        usize::MAX
    } else {
        1
    }
}

/// One look at what a query asks for; `None` when an item changed while the owner was being asked.
fn copy_once(query: &[(String, Id)], result: *mut Id) -> Option<i32> {
    let most = most_wanted(query);
    let found = match find(query, most) {
        Ok(found) => found,
        Err(code) => return Some(code),
    };
    if found.is_empty() {
        return Some(NOT_FOUND);
    }
    if result.is_null() {
        return Some(SUCCESS);
    }
    let secret = asks(query, "r_Data") || asks(query, "r_Ref");
    let mut opened = Items::default();
    for item in found.iter() {
        if secret && keychain_sealed::is_protected(item) {
            match keychain_sealed::open(item) {
                Ok(mut copy) => opened.0.append(&mut copy.0),
                Err(code) => return Some(code),
            }
        } else {
            opened.0.push(item.clone());
        }
    }
    if let Err(code) = opened.iter().try_for_each(|item| may_answer(item, query)) {
        return Some(code);
    }
    if secret && found.iter().any(keychain_sealed::is_protected) {
        if let Err(code) = look_again(&found)? {
            return Some(code);
        }
    }
    // Any limit but one is answered with a list, also when only one item was found.
    let value = if most != 1 {
        let list: Vec<Id> = opened.iter().map(|item| result_for(item, query)).collect();
        let array = collections::array_from(&list);
        // The array retains each element now; drop our temporary ownership.
        list.iter().for_each(|&item| counted::release(item));
        array
    } else {
        result_for(&opened[0], query)
    };
    // SAFETY: the game gave a place for the answer.
    unsafe { *result = value };
    Some(SUCCESS)
}

/// After the owner was asked: `None` when an item is no longer as it was seen. Older items are sealed now.
fn look_again(seen: &[Item]) -> Option<Result<(), i32>> {
    let _guard = LOCK.lock().unwrap();
    let _held = match hold() {
        Ok(held) => held,
        Err(code) => return Some(Err(code)),
    };
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return Some(Err(code)),
    };
    if !are_unchanged(seen, &items) {
        return None;
    }
    let before = Items(items.0.clone());
    seal_older(&mut items);
    let is_newly_sealed = before
        .iter()
        .zip(items.iter())
        .any(|(before, after)| !keychain_keys::is_same_item(before, after));
    if is_newly_sealed && !save(&items) {
        crate::log!("keychain: items saved before sealing could not be written sealed");
    }
    Some(Ok(()))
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
    if !doors::retain_provider(object) {
        doors::core_video_retained(object);
        counted::retain(object);
    }
    object
}

extern "C" fn cf_release(object: Id) {
    // A data provider's release callback runs when its final reference drops.
    if !doors::release_provider(object) {
        doors::core_video_released(object);
        counted::release_for_game(object);
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// `kSecReturnPersistentRef` returns data identifying the item for `kSecValuePersistentRef`.
    #[own_test]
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

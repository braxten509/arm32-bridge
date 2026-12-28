//! Keys as keychain items (`kSecClassKey`): what is stored for a `SecKeyRef`, and finding it again.
//!
//! Used by `super::keychain`, `super::keychain_changes` and `super::security::key_management`. Uses `super::{collections, data,
//! keychain_changes, keychain_file, plist, string}`, `super::security::{keys, key_protection, access_control}`
//! and `crate::apple::shared::counted`.
//!
//! A stored key is its external form under `kSecValueData`, with the attributes `SecKeyCopyAttributes`
//! would answer, so a search by tag, label, type, class or size finds it. Its protection is stored with
//! it and asked before its bytes leave; where that asks for the owner, `super::keychain_sealed` keeps the
//! bytes locked.
//!
//! Main parts, in order: names, completing a new item, storing, checking changes and answers, the key
//! back, then reading entries.

use super::keychain_file::{wipe_value, Item};
use super::security::access_control::ACCESS_CONTROL_FLAGS_KEY;
use super::security::key_protection::{Protection, NOT_EXPORTABLE};
use super::security::keys::{key_item_of, make_key_item_object, Key, KeyItem};
use super::security::keys::{CLASS_PUBLIC, TYPE_CURVE, TYPE_CURVE_OLD, TYPE_RSA};
use super::{collections, data, keychain_changes, keychain_sealed, plist, string};
use crate::apple::shared::properties::property_get;
use crate::apple::shared::{counted, user_check};
use crate::apple_objects::runtime::Id;

/// `kSecClassKey`.
const CLASS_KEYS: &str = "keys";
/// `kSecAttrKeyClassSymmetric`.
const CLASS_SYMMETRIC: &str = "2";
/// The entries that say which key an item holds; a caller cannot say otherwise about a key it names.
const OF_THE_KEY: &[&str] = &["class", "type", "kcls", "bsiz", "esiz", "klbl", "v_Data"];
/// `errSecParam`.
const BAD_PARAMETER: i32 = -50;
/// `errSecDecode`.
const DECODE_ERROR: i32 = -26275;
/// `errSecDataNotAvailable`: the item's bytes cannot be had.
const DATA_NOT_AVAILABLE: i32 = -25316;

/// Fills in a new item from the key it names (`kSecValueRef`) or from its key bytes.
///
/// A named key gives the item its class, bytes, attributes and protection, and a caller who says
/// otherwise is refused. Bytes that claim to be an RSA or curve key must read as one. A key that needs
/// its owner cannot be added, as the owner cannot be checked.
pub(super) fn complete_item(item: &mut Item, reference: Option<Id>) -> Result<(), i32> {
    if let Some(reference) = reference {
        let Some(key_item) = key_item_of(reference) else {
            return Err(BAD_PARAMETER);
        };
        add_named_key(item, key_item)?;
    } else if text(item, "class") == Some(CLASS_KEYS) {
        if let Some(bytes) = bytes(item, "v_Data") {
            match read_key(item, bytes) {
                Some(key) => add_missing(item, KeyItem::new(key).attributes()),
                None if claims_key(item) => return Err(DECODE_ERROR),
                None => {}
            }
        }
    }
    if text(item, "class") == Some(CLASS_KEYS) {
        Protection::from_entries(item).check_owner()?;
    }
    Ok(())
}

/// Keeps newly generated keys, all of them or none; the error is an `OSStatus`.
pub(super) fn store(key_items: &[&KeyItem]) -> Result<(), i32> {
    if key_items.is_empty() {
        return Ok(());
    }
    match keychain_changes::add_items(key_items.iter().map(|key_item| stored_entries(key_item)).collect()) {
        0 => Ok(()),
        status => Err(status),
    }
}

/// Whether `changes` may be made to a stored item: no update loosens what protects a key.
pub(super) fn check_update(item: &Item, changes: &Item) -> Result<(), i32> {
    if entry(changes, "class").is_some() && text(changes, "class") != text(item, "class") {
        return Err(BAD_PARAMETER);
    }
    if text(item, "class") != Some(CLASS_KEYS) {
        return Ok(());
    }
    // The owner was checked by opening the item, before it comes here (`super::keychain_changes`).
    let old = Protection::from_entries(item);
    if entry(changes, "kcls").is_some() && text(changes, "kcls") != text(item, "kcls") {
        return Err(BAD_PARAMETER);
    }
    // The entries as they would be, without the secret: a change comes first and so counts.
    let after: Item = changes
        .iter()
        .chain(item)
        .filter(|(name, _)| name != "v_Data")
        .cloned()
        .collect();
    if Protection::from_entries(&after).is_extractable && !old.is_extractable {
        return Err(BAD_PARAMETER);
    }
    match bytes(changes, "v_Data") {
        Some(changed) if claims_key(&after) && read_key(&after, changed).is_none() => Err(DECODE_ERROR),
        _ => Ok(()),
    }
}

/// Whether a stored item's bytes may be handed out (`kSecReturnData`).
pub(super) fn may_give_data(item: &Item) -> Result<(), i32> {
    if text(item, "class") != Some(CLASS_KEYS) {
        return Ok(());
    }
    let read = bytes(item, "v_Data").and_then(|bytes| read_key(item, bytes));
    let is_private = text(item, "kcls") != Some(CLASS_PUBLIC) || read.is_some_and(|key| key.is_private());
    Protection::from_entries(item).may_export(is_private).map_err(|status| {
        if status == NOT_EXPORTABLE {
            DATA_NOT_AVAILABLE
        } else {
            status
        }
    })
}

/// Whether reading this item asks the owner something.
pub(super) fn asks_owner(item: &Item) -> bool {
    keychain_sealed::is_protected(item)
}

/// What a query says about asking the owner: its words, whether it may ask, and its checked `LAContext`.
pub(super) fn asking(query: &[(String, Id)]) -> user_check::Asking {
    let value = |name: &str| query.iter().find(|(key, _)| key == name).map_or(0, |&(_, value)| value);
    let words = |object: Id| {
        if object == 0 {
            String::new()
        } else {
            string::get(object)
        }
    };
    let context = value("u_AuthCtx");
    let held = |key: &'static str| {
        if context == 0 {
            0
        } else {
            property_get(context, key).unwrap_or(0)
        }
    };
    let mut reason = words(value("u_OpPrompt"));
    if reason.is_empty() {
        reason = words(held("localizedReason") as Id);
    }
    user_check::Asking {
        reason,
        silent: words(value("u_AuthUI")) == "u_AuthUIF" || held("interactionNotAllowed") != 0,
        passed: user_check::passed(context).into_iter().collect(),
    }
}

/// Whether a key item can be answered with a `SecKeyRef`: broken bytes are an error, not nothing.
pub(super) fn may_give_reference(item: &Item) -> Result<(), i32> {
    let is_broken = text(item, "class") == Some(CLASS_KEYS)
        && bytes(item, "v_Data").and_then(|bytes| read_key(item, bytes)).is_none();
    if is_broken {
        Err(DECODE_ERROR)
    } else {
        Ok(())
    }
}

/// Whether the item holds the very key a query names with `kSecValueRef`.
pub(super) fn matches_reference(item: &Item, reference: Id) -> bool {
    let Some(key_item) = key_item_of(reference) else {
        return false;
    };
    if text(item, "class") != Some(CLASS_KEYS) {
        return false;
    }
    if entry(item, keychain_sealed::SEALED_KEY).is_none() {
        return bytes(item, "v_Data") == Some(&*key_item.key.external());
    }
    // Sealed bytes can't be compared: the public key's hash and the half say which key it is.
    let named = key_item.attributes();
    ["klbl", "kcls"].iter().all(|name| {
        entry(item, name)
            .zip(entry(&named, name))
            .is_some_and(|(one, other)| is_same(one, other))
    })
}

/// Whether two items hold the same entries with the same values.
pub(super) fn is_same_item(one: &Item, other: &Item) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .all(|(name, value)| entry(other, name).is_some_and(|kept| is_same(value, kept)))
}

/// A new `SecKeyRef` for a stored key item, or 0 when the item is none.
pub(super) fn key_reference(item: &Item) -> Id {
    if text(item, "class") != Some(CLASS_KEYS) {
        return 0;
    }
    let Some(key) = bytes(item, "v_Data").and_then(|bytes| read_key(item, bytes)) else {
        return 0;
    };
    let mut key_item = KeyItem::new(key);
    key_item.application_tag = bytes(item, "atag").map(<[u8]>::to_vec);
    key_item.label = text(item, "labl").map(str::to_string);
    key_item.is_permanent = true;
    key_item.protection = Protection::from_entries(item);
    make_key_item_object(key_item).unwrap_or(0)
}

/// Makes a `CFData` of a stored item's bytes, empty when it has none.
pub(super) fn stored_data(item: &Item) -> Id {
    data::make(bytes(item, "v_Data").unwrap_or_default())
}

/// An immutable dictionary of these entries and `more` objects, which alone holds what is in it.
///
/// The `more` objects are the caller's to give: they are released here. The entries' data is wiped.
pub(crate) fn dictionary_of(mut entries: Item, more: impl IntoIterator<Item = (Id, Id)>) -> Id {
    let pairs: Vec<(Id, Id)> = entries
        .iter()
        .map(|(name, value)| (string::make(name), plist::to_immutable_object(value)))
        .chain(more)
        .collect();
    entries.iter_mut().for_each(|(_, value)| wipe_value(value));
    let dictionary = collections::dictionary_from(&pairs);
    for (key, value) in pairs {
        counted::release(key);
        counted::release(value);
    }
    dictionary
}

/// Gives an item a named key's entries. What says which key it is, or how it is protected, is the
/// key's own: a caller may ask for more protection, never for less or for something else.
fn add_named_key(item: &mut Item, key_item: &KeyItem) -> Result<(), i32> {
    let mut entries = stored_entries(key_item);
    let differs = |name: &str| {
        entry(item, name)
            .zip(entry(&entries, name))
            .is_some_and(|(given, own)| !is_same(given, own))
    };
    let is_other_key = OF_THE_KEY.iter().any(|name| differs(name));
    let own = &key_item.protection;
    let asked = Protection::from_entries(item);
    let loosens = entry(item, "extr").is_some() && asked.is_extractable && !own.is_extractable
        || entry(item, "tkid").is_some() && !own.is_in_enclave
        || differs("pdmn")
        || differs(ACCESS_CONTROL_FLAGS_KEY);
    if is_other_key || loosens {
        entries.iter_mut().for_each(|(_, value)| wipe_value(value));
        return Err(BAD_PARAMETER);
    }
    add_missing(item, entries);
    Ok(())
}

/// The entries a key is stored with.
fn stored_entries(key_item: &KeyItem) -> Item {
    let mut entries = key_item.attributes();
    if let Some(flags) = key_item.protection.access_flags {
        entries.push((
            ACCESS_CONTROL_FLAGS_KEY.to_string(),
            plist::Value::Integer(flags as i64),
        ));
    }
    entries.push((
        "v_Data".to_string(),
        plist::Value::Data(key_item.key.external().to_vec()),
    ));
    entries
}

/// Adds the entries the item does not say itself, and wipes the ones it does.
fn add_missing(item: &mut Item, entries: Item) {
    for (name, mut value) in entries {
        if entry(item, &name).is_none() {
            item.push((name, value));
        } else {
            wipe_value(&mut value);
        }
    }
}

/// The key in an item's bytes, read as its type and class say.
fn read_key(item: &Item, bytes: &[u8]) -> Option<Key> {
    Key::from_external(bytes, text(item, "type"), text(item, "kcls"))
}

/// Whether an item says it holds an RSA or elliptic-curve key, which its bytes then must be.
fn claims_key(item: &Item) -> bool {
    let kind = entry(item, "type").map(as_text);
    let is_pair_type = kind.is_some_and(|kind| [TYPE_RSA, TYPE_CURVE, TYPE_CURVE_OLD].contains(&kind.as_str()));
    is_pair_type && text(item, "kcls") != Some(CLASS_SYMMETRIC)
}

/// Whether two entry values say the same, a number and its text alike.
fn is_same(one: &plist::Value, other: &plist::Value) -> bool {
    match (one, other) {
        (plist::Value::Data(one), plist::Value::Data(other)) => one == other,
        (plist::Value::Data(_), _) | (_, plist::Value::Data(_)) => false,
        _ => as_text(one) == as_text(other),
    }
}

/// A plain value as text; a flag is 1 or 0.
fn as_text(value: &plist::Value) -> String {
    match value {
        plist::Value::String(text) => text.clone(),
        plist::Value::Integer(number) => number.to_string(),
        plist::Value::Unsigned(number) => number.to_string(),
        plist::Value::Real(number) => number.to_string(),
        plist::Value::Bool(flag) => u8::from(*flag).to_string(),
        _ => String::new(),
    }
}

fn entry<'a>(item: &'a Item, name: &str) -> Option<&'a plist::Value> {
    item.iter().find(|(key, _)| key == name).map(|(_, value)| value)
}

fn text<'a>(item: &'a Item, name: &str) -> Option<&'a str> {
    match entry(item, name) {
        Some(plist::Value::String(text)) => Some(text),
        _ => None,
    }
}

fn bytes<'a>(item: &'a Item, name: &str) -> Option<&'a [u8]> {
    match entry(item, name) {
        Some(plist::Value::Data(bytes)) => Some(bytes),
        _ => None,
    }
}

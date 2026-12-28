//! The keychain calls that change items: `SecItemAdd`, `SecItemUpdate` and `SecItemDelete`.
//!
//! Used by `super::keychain`, which registers them, and by `super::keychain_keys` for keys the Security
//! framework made. Uses `super::{keychain, keychain_file, keychain_keys, keychain_sealed, plist, security}`
//! and `crate::apple::shared::user_check`.
//!
//! Each call first refuses a group that is not the app's, then asks the owner what must be asked, and only then
//! takes the keychain's lock and the shared groups' (`keychain_file::hold`) around reading and writing.
//!
//! Main parts, in order: an item from a caller's attributes, adding, updating, then deleting.

use super::keychain::{find, identity, is_control, matches, may_answer, next_row, query_pairs, result_for};
use super::keychain::{seal_older, AUTH_FAILED, BAD_PARAMETER, DUPLICATE, LOCK, MOST_TRIES};
use super::keychain::{MISSING_ENTITLEMENT, NOT_FOUND, ROW_KEY, SUCCESS};
use super::keychain_file::{foreign, hold, load, put_in_default_group, save, wipe_value, Item, Items};
use super::security::access_control::{self, ACCESS_CONTROL_FLAGS_KEY};
use super::{keychain_keys, keychain_sealed, plist};
use crate::apple::shared::user_check;
use crate::apple_objects::runtime::Id;

fn item_from(attributes: &[(String, Id)]) -> Result<Items, i32> {
    let has_access_control = attributes.iter().any(|(key, _)| key == "accc");
    let has_accessible = attributes.iter().any(|(key, _)| key == "pdmn");
    if has_access_control && has_accessible {
        return Err(BAD_PARAMETER);
    }
    let mut items = Items(vec![Vec::new()]);
    let item = &mut items[0];
    for (key, value) in attributes {
        // Entries of ours are not the caller's to give.
        if (is_control(key) && key != "v_Data") || key == "v_Ref" || key.starts_with("gb_") {
            continue;
        }
        if key == "accc" {
            let Some((protection, flags)) = access_control::access_control_parts(*value) else {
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
    Ok(items)
}

pub(super) extern "C" fn add(attributes: Id, result: *mut Id) -> i32 {
    let attributes = query_pairs(attributes);
    if foreign(&attributes) {
        return MISSING_ENTITLEMENT;
    }
    user_check::with_asking(keychain_keys::asking(&attributes), || add_item(&attributes, result))
}

fn add_item(attributes: &[(String, Id)], result: *mut Id) -> i32 {
    let reference = attributes
        .iter()
        .find(|(key, _)| key == "v_Ref")
        .map(|(_, value)| *value);
    let saved = item_from(attributes).and_then(|mut new_items| {
        keychain_keys::complete_item(&mut new_items[0], reference)?;
        // Before saving: an item is not kept when what was asked back about it cannot be given.
        if !result.is_null() {
            may_answer(&new_items[0], attributes)?;
        }
        // Only now: whatever had to ask the owner has asked.
        let _guard = LOCK.lock().unwrap();
        let _held = hold()?;
        insert(new_items)
    });
    match saved {
        Ok(items) => {
            if !result.is_null() {
                // Return whichever representation was requested (key reference, persistent reference, etc.).
                if let Some(saved) = items.last() {
                    unsafe { *result = result_for(saved, attributes) };
                }
            }
            SUCCESS
        }
        Err(code) => code,
    }
}

/// Saves new items, all or none, and gives the whole keychain with them last, still open.
///
/// Called under `LOCK` and `hold`. None is saved when one has the identity of an item that is there, or of another new one, or is for its
/// owner alone and can't be sealed.
fn insert(mut new_items: Items) -> Result<Items, i32> {
    let mut items = load()?;
    let first_new = items.len();
    for mut new_item in std::mem::take(&mut new_items.0) {
        // Before its identity is taken: the group is part of it.
        put_in_default_group(&mut new_item);
        let new_identity = identity(&new_item);
        let is_there = items.iter().any(|item| identity(item) == new_identity);
        // Added before the answer either way, so that it is wiped with the others.
        new_item.push((ROW_KEY.into(), plist::Value::Integer(next_row(&items))));
        items.push(new_item);
        if is_there {
            return Err(DUPLICATE);
        }
    }
    let mut kept = Items(items.0.clone());
    seal_older(&mut kept[..first_new]);
    kept[first_new..].iter_mut().try_for_each(keychain_sealed::seal)?;
    if save(&kept) {
        Ok(items)
    } else {
        Err(BAD_PARAMETER)
    }
}

/// Saves items the Security framework made itself, all or none, answering an `OSStatus`.
pub(super) fn add_items(new_items: Vec<Item>) -> i32 {
    let _guard = LOCK.lock().unwrap();
    let _held = match hold() {
        Ok(held) => held,
        Err(code) => return code,
    };
    insert(Items(new_items)).map_or_else(|code| code, |_| SUCCESS)
}

pub(super) extern "C" fn update(query: Id, changes: Id) -> i32 {
    let query = query_pairs(query);
    let changes = query_pairs(changes);
    // Neither the items asked for nor where they are to move may be another's.
    if foreign(&query) || foreign(&changes) {
        return MISSING_ENTITLEMENT;
    }
    let changes = match item_from(&changes) {
        Ok(items) => items,
        Err(code) => return code,
    };
    user_check::with_asking(keychain_keys::asking(&query), || {
        (0..MOST_TRIES)
            .find_map(|_| update_once(&query, &changes[0]))
            .unwrap_or(AUTH_FAILED)
    })
}

/// One go at an update; `None` when an item changed while its owner was being asked.
///
/// An item behind an access control is only changed for its owner, so no update takes that away unasked.
fn update_once(query: &[(String, Id)], changes: &Item) -> Option<i32> {
    let found = match find(query, usize::MAX) {
        Ok(found) => found,
        Err(code) => return Some(code),
    };
    if found.is_empty() {
        return Some(NOT_FOUND);
    }
    let protected: Vec<&Item> = found
        .iter()
        .filter(|item| keychain_sealed::is_protected(item))
        .collect();
    let mut opened = Items::default();
    for item in &protected {
        match keychain_sealed::open(item) {
            Ok(mut copy) => opened.0.append(&mut copy.0),
            Err(code) => return Some(code),
        }
    }
    // The owner has answered; the items are read again, and what was opened must be as it was seen.
    let _guard = LOCK.lock().unwrap();
    let _held = match hold() {
        Ok(held) => held,
        Err(code) => return Some(code),
    };
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return Some(code),
    };
    let mut changed = Vec::new();
    for (place, item) in items.iter_mut().enumerate() {
        if !matches(item, query) {
            continue;
        }
        let asked = protected
            .iter()
            .position(|seen| keychain_keys::is_same_item(seen, item));
        match asked {
            Some(number) => {
                item.iter_mut().for_each(|(_, value)| wipe_value(value));
                item.clone_from(&opened[number]);
            }
            // It was not there, or not so, when the owner was asked.
            None if keychain_sealed::is_protected(item) => return None,
            None => {}
        }
        if let Err(code) = apply(item, changes) {
            return Some(code);
        }
        changed.push(place);
    }
    if changed.is_empty() {
        return Some(NOT_FOUND);
    }
    // An update may not make two items share the same primary identity.
    let identities: Vec<_> = items.iter().map(identity).collect();
    if (1..identities.len()).any(|i| identities[..i].contains(&identities[i])) {
        return Some(DUPLICATE);
    }
    for (place, item) in items.iter_mut().enumerate() {
        match keychain_sealed::seal(item) {
            // An older item that was not changed stays readable as it was.
            Err(code) if changed.contains(&place) => return Some(code),
            _ => {}
        }
    }
    Some(if save(&items) { SUCCESS } else { BAD_PARAMETER })
}

/// Puts an update's entries over an item's, when they may be.
fn apply(item: &mut Item, changes: &Item) -> Result<(), i32> {
    keychain_keys::check_update(item, changes)?;
    for (key, value) in changes {
        match item.iter_mut().find(|(entry_key, _)| entry_key == key) {
            Some(entry) => {
                wipe_value(&mut entry.1);
                entry.1 = value.clone();
            }
            None => item.push((key.clone(), value.clone())),
        }
    }
    Ok(())
}

pub(super) extern "C" fn delete(query: Id) -> i32 {
    let query = query_pairs(query);
    if foreign(&query) {
        return MISSING_ENTITLEMENT;
    }
    let _guard = LOCK.lock().unwrap();
    let _held = match hold() {
        Ok(held) => held,
        Err(code) => return code,
    };
    let mut items = match load() {
        Ok(items) => items,
        Err(code) => return code,
    };
    let (removed, kept): (Vec<Item>, Vec<Item>) = std::mem::take(&mut items.0)
        .into_iter()
        .partition(|item| matches(item, &query));
    let (removed, kept) = (Items(removed), Items(kept));
    if removed.is_empty() {
        return NOT_FOUND;
    }
    if save(&kept) {
        SUCCESS
    } else {
        BAD_PARAMETER
    }
}

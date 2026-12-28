//! Keychain items behind an access control: their bytes are stored locked and open only for the owner.
//!
//! Used by `super::keychain` and `super::keychain_changes`. Uses `super::{keychain_file, plist}`, `super::security::key_protection` and
//! `crate::apple::shared::user_check`, whose phone service holds the keys in Android's Keystore.
//!
//! The keychain's file lies in the game's home, so what needs a finger, face or the phone's lock is not
//! written there in the open: it is sealed with a key that Android opens only for that check, and the
//! item is marked with the check that opens it. Saving asks nobody.
//!
//! Without a phone that can keep such a key, a new protected item is refused and a sealed one stays closed. An item of this kind saved before
//! there was sealing still reads, after the check, and is sealed at the next chance.
//!
//! Main parts, in order: the mark, what is protected, sealing, and opening.

use super::keychain_file::{wipe_value, Item, Items};
use super::plist;
use super::security::key_protection::{refusal_status, Protection};
use crate::apple::shared::user_check::{self, Demand, Method};

/// The entry that marks sealed bytes and says which check opens them.
pub(super) const SEALED_KEY: &str = "gb_sealed";
const BYTES_KEY: &str = "v_Data";
/// Follows the method in the mark when the phone's lock is demanded as well.
const AND_PASSCODE: &str = "+code";
/// `errSecAuthFailed`.
const AUTH_FAILED: i32 = -25293;

fn mark(item: &Item) -> Option<&str> {
    item.iter()
        .find(|(key, _)| key == SEALED_KEY)
        .and_then(|(_, value)| match value {
            plist::Value::String(text) => Some(text.as_str()),
            _ => None,
        })
}

fn bytes(item: &Item) -> Option<&[u8]> {
    item.iter()
        .find(|(key, _)| key == BYTES_KEY)
        .and_then(|(_, value)| match value {
            plist::Value::Data(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
}

/// Whether the item's bytes are only given to its checked owner.
pub(super) fn is_protected(item: &Item) -> bool {
    mark(item).is_some() || Protection::from_entries(item).needs_owner()
}

/// Seals a protected item's bytes where they are open; anything else stays as it is.
///
/// The error is `errSecAuthFailed`: there is no way to keep them for the owner alone.
pub(super) fn seal(item: &mut Item) -> Result<(), i32> {
    let protection = Protection::from_entries(item);
    if mark(item).is_some() || !protection.needs_owner() {
        return Ok(());
    }
    let demand = protection.demand().ok_or(AUTH_FAILED)?;
    let Some(sealed) = bytes(item).and_then(|bytes| user_check::seal(demand.method, bytes)) else {
        // Nothing secret to keep: an item without bytes.
        return if bytes(item).is_none() {
            Ok(())
        } else {
            Err(AUTH_FAILED)
        };
    };
    if let Some((_, value)) = item.iter_mut().find(|(key, _)| key == BYTES_KEY) {
        wipe_value(value);
        *value = plist::Value::Data(sealed);
    }
    let mut word = demand.method.word().to_string();
    if demand.passcode_too {
        word.push_str(AND_PASSCODE);
    }
    item.push((SEALED_KEY.to_string(), plist::Value::String(word)));
    Ok(())
}

/// A copy of the item with its bytes in the open, once the owner passed what it demands.
///
/// Called without the keychain's lock: the phone's prompt is up while this waits.
pub(super) fn open(item: &Item) -> Result<Items, i32> {
    let Some(word) = mark(item) else {
        Protection::from_entries(item).check_owner()?;
        return Ok(Items(vec![item.clone()]));
    };
    let (word, passcode_too) = match word.strip_suffix(AND_PASSCODE) {
        Some(word) => (word, true),
        None => (word, false),
    };
    let method = Method::from_word(word).ok_or(AUTH_FAILED)?;
    let demand = Demand { method, passcode_too };
    let opened = user_check::open_sealed(demand, bytes(item).unwrap_or_default()).map_err(refusal_status)?;
    let mut copy: Item = item
        .iter()
        .filter(|(key, _)| key != SEALED_KEY && key != BYTES_KEY)
        .cloned()
        .collect();
    copy.push((BYTES_KEY.to_string(), plist::Value::Data(opened)));
    Ok(Items(vec![copy]))
}

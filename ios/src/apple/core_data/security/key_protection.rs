//! What keeps a key's bytes in and its private half from being used: extractable, enclave and access control.
//!
//! Used by `super::keys`, `super::key_management` and `crate::apple::core_data::keychain_keys`.
//! Uses `super::access_control`, `crate::apple::core_data::{collections, plist, string}` and
//! `crate::apple::shared::user_check`.
//!
//! The protection stays with the key: in its object, and in the keychain under Apple's attribute names.
//!
//! A new key takes one only where Apple keeps it (`super::key_management`).
//! A key that needs the owner's presence, a passcode or biometry is checked every time it would be made,
//! used or handed out, for exactly what its access control demands (`user_check`). Without a phone nobody
//! can be checked, so those calls fail.
//!
//! Main parts, in order: names and numbers, `Protection`, reading it from a caller's attributes and from
//! a stored item, writing it, and what it refuses.

use crate::apple::core_data::{collections, plist, string};
use crate::apple::shared::user_check;
use crate::apple_objects::runtime::Id;

use super::access_control::{access_control_parts, ACCESS_CONTROL_FLAGS_KEY};
use super::keys::SECURE_ENCLAVE;
use super::{AUTH_FAILED, PARAM_ERROR};

/// `errSecInteractionNotAllowed` and `errSecUserCanceled`.
const INTERACTION_NOT_ALLOWED: i32 = -25308;
const USER_CANCELED: i32 = -128;
/// `errSecUnimplemented`, what Apple answers when a key's bytes cannot be exported.
pub const NOT_EXPORTABLE: i32 = -4;
/// The names of `kSecAttrIsExtractable`, `kSecAttrTokenID`, `kSecAttrAccessible` and `kSecAttrAccessControl`.
const EXTRACTABLE: &str = "extr";
const TOKEN: &str = "tkid";
const ACCESSIBLE: &str = "pdmn";
const ACCESS_CONTROL: &str = "accc";
/// The `SecAccessControlCreateFlags` that ask nothing of the owner: private key usage, "or" and "and".
const FLAGS_ASKING_NOTHING: usize = 1 << 30 | 1 << 14 | 1 << 15;

/// How a key is protected.
#[derive(Clone)]
pub struct Protection {
    /// `false` only for an enclave key or an item stored that way.
    pub is_extractable: bool,
    /// Asked for in the Secure Enclave. It is an ordinary key kept by us; its private half stays in.
    pub is_in_enclave: bool,
    /// `kSecAttrAccessible`, or the protection of the access control.
    pub accessible: Option<String>,
    /// The flags of `kSecAttrAccessControl`, when the key has one.
    pub access_flags: Option<usize>,
}

impl Default for Protection {
    fn default() -> Protection {
        Protection {
            is_extractable: true,
            is_in_enclave: false,
            accessible: None,
            access_flags: None,
        }
    }
}

impl Protection {
    /// Adds what a caller's attribute dictionary says. The error is an `OSStatus`.
    ///
    /// Apple ignores `kSecAttrIsExtractable` on an ordinary key, so it is read for an enclave key only.
    pub fn read_attributes(&mut self, dictionary: Id) -> Result<(), i32> {
        let value = |name| collections::dictionary_named(dictionary, name);
        let text = |name| Some(value(name)).filter(|&found| found != 0 && string::is_string(found));
        let extractable = value(EXTRACTABLE);
        if extractable != 0 && self.is_in_enclave {
            self.is_extractable = if collections::is_number(extractable) {
                collections::number_as_f64(extractable) != 0.0
            } else {
                text(EXTRACTABLE).is_some_and(|found| says_yes(&string::get(found)))
            };
        }
        if let Some(accessible) = text(ACCESSIBLE) {
            self.accessible = Some(string::get(accessible));
        }
        let control = value(ACCESS_CONTROL);
        if control != 0 {
            let (accessible, flags) = access_control_parts(control).ok_or(PARAM_ERROR)?;
            self.accessible = Some(accessible);
            self.access_flags = Some(flags);
        }
        Ok(())
    }

    /// What a stored keychain item says.
    pub fn from_entries(item: &[(String, plist::Value)]) -> Protection {
        let value = |name: &str| item.iter().find(|(key, _)| key == name).map(|(_, value)| value);
        let text = |name: &str| match value(name) {
            Some(plist::Value::String(text)) => Some(text.clone()),
            _ => None,
        };
        let is_extractable = match value(EXTRACTABLE) {
            None => true,
            Some(plist::Value::Bool(flag)) => *flag,
            Some(plist::Value::Integer(number)) => *number != 0,
            Some(plist::Value::Unsigned(number)) => *number != 0,
            Some(plist::Value::Real(number)) => *number != 0.0,
            Some(plist::Value::String(text)) => says_yes(text),
            Some(_) => false,
        };
        let access_flags = match value(ACCESS_CONTROL_FLAGS_KEY) {
            Some(plist::Value::Integer(flags)) => Some(*flags as usize),
            _ => None,
        };
        Protection {
            is_extractable,
            is_in_enclave: value(TOKEN).is_some(),
            accessible: text(ACCESSIBLE),
            access_flags,
        }
    }

    /// The keychain entries for this protection, apart from `kSecAttrIsExtractable`, which every key has.
    pub fn entries(&self) -> Vec<(String, plist::Value)> {
        let mut entries = Vec::new();
        if self.is_in_enclave {
            entries.push((TOKEN.to_string(), plist::Value::String(SECURE_ENCLAVE.into())));
        }
        if let Some(accessible) = &self.accessible {
            entries.push((ACCESSIBLE.to_string(), plist::Value::String(accessible.clone())));
        }
        entries
    }

    /// Whether the owner has to prove it is them before the key may be used.
    ///
    /// Only the access control's flags ask that; `kSecAttrAccessible` alone asks nothing at use.
    pub fn needs_owner(&self) -> bool {
        self.access_flags
            .is_some_and(|flags| flags & !FLAGS_ASKING_NOTHING != 0)
    }

    /// What has to be passed before use; `None` when nothing the phone can ask would do.
    pub fn demand(&self) -> Option<user_check::Demand> {
        self.access_flags.and_then(user_check::demand)
    }

    /// Passes when nothing is asked of the owner or the owner was checked; else `errSecAuthFailed`, or what
    /// Apple says when the owner gave up or nothing may be put up.
    pub fn check_owner(&self) -> Result<(), i32> {
        if !self.needs_owner() {
            return Ok(());
        }
        let demand = self.demand().ok_or(AUTH_FAILED)?;
        user_check::check_owner(demand).map_err(refusal_status)
    }

    /// Whether the key's private operations may run now. A public half is free to use.
    pub fn may_use(&self, is_private: bool) -> Result<(), i32> {
        if is_private {
            self.check_owner()
        } else {
            Ok(())
        }
    }

    /// Whether the key's bytes may be handed out; the error is an `OSStatus`.
    pub fn may_export(&self, is_private: bool) -> Result<(), i32> {
        if !self.is_extractable || is_private && self.is_in_enclave {
            return Err(NOT_EXPORTABLE);
        }
        self.may_use(is_private)
    }
}

/// The `OSStatus` for an owner who was not checked.
pub fn refusal_status(refusal: user_check::Refusal) -> i32 {
    match refusal {
        user_check::Refusal::CannotCheck => AUTH_FAILED,
        user_check::Refusal::MayNotAsk => INTERACTION_NOT_ALLOWED,
        user_check::Refusal::Cancelled => USER_CANCELED,
    }
}

/// Whether a text stands for true.
fn says_yes(text: &str) -> bool {
    !["0", "false", "no"].iter().any(|no| text.eq_ignore_ascii_case(no))
}

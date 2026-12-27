//! `SecKeyRef`: what a key is, and making and reading the object that holds one.
//!
//! Used by the other key files here, `super::trust`, `super::pkcs12`, and
//! `crate::apple::core_data::{keychain, keychain_keys, security_key}`.
//!
//! Uses `super::{elliptic_curve, rsa, key_algorithms, key_protection}`, `crate::apple_system::secret_bytes`,
//! `crate::apple::core_data::{crypto, plist}` and the shared object helpers.
//!
//! Main parts, in order: attribute values, `Key`, `KeyItem`, a key's attributes, and the object.

use std::sync::OnceLock;

use crate::apple::core_data::crypto::sha1;
use crate::apple::core_data::plist;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::secret_bytes::SecretBytes;
use crate::loader::symbols::Registry;

use super::key_algorithms::Refusal;
use super::key_protection::Protection;
use super::{elliptic_curve, rsa};

/// The values of `kSecAttrKeyType`: RSA, the prime curves, and the old name of the curves.
pub const TYPE_RSA: &str = "42";
pub const TYPE_CURVE: &str = "73";
pub const TYPE_CURVE_OLD: &str = "43";
/// The values of `kSecAttrKeyClass`.
pub const CLASS_PUBLIC: &str = "0";
pub const CLASS_PRIVATE: &str = "1";
/// `kSecAttrTokenIDSecureEnclave`.
pub const SECURE_ENCLAVE: &str = "com.apple.setoken";

const KEY_INSTANCE_SIZE: usize = 16;
const KEY_POINTER_OFFSET: usize = 8;

static KEY_CLASS: OnceLock<Class> = OnceLock::new();
static KEY_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// An RSA or elliptic-curve public or private key.
pub enum Key {
    RsaPublic(rsa::PublicKey),
    RsaPrivate(Box<rsa::PrivateKey>),
    EcPublic(elliptic_curve::PublicKey),
    EcPrivate(elliptic_curve::PrivateKey),
}

impl Key {
    /// Reads Apple's external form. `key_type` and `key_class` are the attribute values, when known.
    pub fn from_external(bytes: &[u8], key_type: Option<&str>, key_class: Option<&str>) -> Option<Key> {
        let is_rsa = match key_type {
            Some(TYPE_RSA) => Some(true),
            Some(TYPE_CURVE | TYPE_CURVE_OLD) => Some(false),
            None => None,
            Some(_) => return None,
        };
        let is_private = match key_class {
            Some(CLASS_PRIVATE) => Some(true),
            Some(CLASS_PUBLIC) => Some(false),
            None => None,
            Some(_) => return None,
        };
        let rsa_private = || rsa::PrivateKey::from_der(bytes).map(|key| Key::RsaPrivate(Box::new(key)));
        let rsa_public = || rsa::PublicKey::from_der(bytes).map(Key::RsaPublic);
        let curve_private = || elliptic_curve::PrivateKey::from_x963(bytes).map(Key::EcPrivate);
        let curve_public = || elliptic_curve::PublicKey::from_x963(bytes).map(Key::EcPublic);
        match (is_rsa, is_private) {
            (Some(true), Some(true)) => rsa_private(),
            (Some(true), Some(false)) => rsa_public(),
            (Some(true), None) => rsa_public().or_else(rsa_private),
            (Some(false), Some(true)) => curve_private(),
            (Some(false), Some(false)) => curve_public(),
            (Some(false), None) => curve_public().or_else(curve_private),
            (None, Some(true)) => rsa_private().or_else(curve_private),
            (None, _) => rsa_public().or_else(curve_public),
        }
    }

    /// `SecKeyGetBlockSize`: the bytes of an RSA modulus or of a curve's coordinate.
    pub fn block_size(&self) -> usize {
        match self {
            Key::RsaPublic(key) => key.block_size(),
            Key::RsaPrivate(key) => key.public.block_size(),
            Key::EcPublic(key) => key.curve.field_bytes(),
            Key::EcPrivate(key) => key.public.curve.field_bytes(),
        }
    }

    /// Key size in bits, matching `kSecAttrKeySizeInBits`.
    pub fn bits(&self) -> usize {
        match self {
            Key::RsaPublic(key) => key.bits(),
            Key::RsaPrivate(key) => key.public.bits(),
            Key::EcPublic(key) => key.curve.bits(),
            Key::EcPrivate(key) => key.public.curve.bits(),
        }
    }

    pub fn is_private(&self) -> bool {
        matches!(self, Key::RsaPrivate(_) | Key::EcPrivate(_))
    }

    pub fn is_rsa(&self) -> bool {
        matches!(self, Key::RsaPublic(_) | Key::RsaPrivate(_))
    }

    /// The public half: of a public key, itself.
    pub fn public_key(&self) -> Key {
        match self {
            Key::RsaPublic(key) => Key::RsaPublic(key.clone()),
            Key::RsaPrivate(key) => Key::RsaPublic(key.public.clone()),
            Key::EcPublic(key) => Key::EcPublic(key.clone()),
            Key::EcPrivate(key) => Key::EcPublic(key.public.clone()),
        }
    }

    /// Apple's external form: PKCS#1 for RSA, `04 X Y` or `04 X Y K` for the curves.
    pub(crate) fn external(&self) -> SecretBytes {
        match self {
            Key::RsaPublic(key) => SecretBytes::from_vector(key.to_der()),
            Key::RsaPrivate(key) => SecretBytes::copy_of(key.to_pkcs1_der()),
            Key::EcPublic(key) => SecretBytes::copy_of(&key.encoded),
            Key::EcPrivate(key) => key.to_x963(),
        }
    }
}

/// A key with what was said about it when it was made.
pub struct KeyItem {
    pub key: Key,
    /// `kSecAttrApplicationTag`.
    pub application_tag: Option<Vec<u8>>,
    /// `kSecAttrLabel`.
    pub label: Option<String>,
    /// `kSecAttrIsPermanent`: kept in the keychain.
    pub is_permanent: bool,
    /// Whether its bytes may leave and who has to be checked before it is used.
    pub protection: Protection,
}

impl KeyItem {
    pub fn new(key: Key) -> KeyItem {
        KeyItem {
            key,
            application_tag: None,
            label: None,
            is_permanent: false,
            protection: Protection::default(),
        }
    }

    /// The key, for an operation: a private one only when its protection lets it be used now.
    pub(super) fn usable(&self) -> Result<&Key, Refusal> {
        self.protection
            .may_use(self.key.is_private())
            .map_err(|status| Refusal {
                status,
                reason: "Nobody can be checked here, and this key needs its owner.",
            })?;
        Ok(&self.key)
    }

    /// The key's bytes, when its protection lets them be handed out.
    pub(super) fn exported(&self) -> Result<SecretBytes, Refusal> {
        self.protection
            .may_export(self.key.is_private())
            .map_err(|status| Refusal {
                status,
                reason: "This key's bytes cannot be exported.",
            })?;
        Ok(self.key.external())
    }

    /// The attributes `SecKeyCopyAttributes` answers and the keychain searches by, under Apple's key names.
    ///
    /// `kSecAttrApplicationLabel` is the SHA-1 of the public key's external form, so both halves of a
    /// pair share it. Apple calls every key private and permanent here, and lets an RSA public key
    /// decrypt.
    pub fn attributes(&self) -> Vec<(String, plist::Value)> {
        let key = &self.key;
        let private = key.is_private();
        let rsa = key.is_rsa();
        let key_type = if rsa { TYPE_RSA } else { TYPE_CURVE };
        let key_class = if private { CLASS_PRIVATE } else { CLASS_PUBLIC };
        let application_label = sha1(&key.public_key().external()).to_vec();
        let flag = plist::Value::Bool;
        let mut entries = vec![
            ("class", plist::Value::String("keys".into())),
            ("type", plist::Value::String(key_type.into())),
            ("kcls", plist::Value::String(key_class.into())),
            ("bsiz", plist::Value::Integer(key.bits() as i64)),
            ("esiz", plist::Value::Integer(key.bits() as i64)),
            ("klbl", plist::Value::Data(application_label)),
            ("encr", flag(!private)),
            ("decr", flag(private || rsa)),
            ("sign", flag(private)),
            ("vrfy", flag(!private)),
            ("drve", flag(private && !rsa)),
            ("wrap", flag(!private)),
            ("unwp", flag(private)),
            ("perm", flag(true)),
            ("priv", flag(true)),
            ("modi", flag(true)),
            ("extr", flag(self.protection.is_extractable)),
            ("sens", flag(false)),
            ("asen", flag(false)),
            ("next", flag(false)),
            ("snrc", flag(false)),
            ("vyrc", flag(false)),
        ];
        if let Some(tag) = &self.application_tag {
            entries.push(("atag", plist::Value::Data(tag.clone())));
        }
        if let Some(label) = &self.label {
            entries.push(("labl", plist::Value::String(label.clone())));
        }
        let protection = self.protection.entries();
        entries
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .chain(protection)
            .collect()
    }
}

/// Makes `__SecKey` and its `CFTypeID`.
pub(super) fn register(_registry: &mut Registry) {
    let class = define_class("__SecKey", "NSObject", KEY_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = KEY_CLASS.set(class);
    let _ = KEY_TYPE_ID.set(type_id);
}

/// Allocates a counted `SecKeyRef` holding `item`.
pub fn make_key_item_object(item: KeyItem) -> Option<Id> {
    let class = *KEY_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    unsafe { *((object + KEY_POINTER_OFFSET) as *mut *mut KeyItem) = Box::into_raw(Box::new(item)) };
    counted::track(object, cleanup_key);
    Some(object)
}

/// Allocates a `SecKeyRef` for a key nothing else was said about.
pub fn make_key_object(key: Key) -> Option<Id> {
    make_key_item_object(KeyItem::new(key))
}

/// Builds a `SecKeyRef` from an external form, as the keychain and `SecKeyRawVerify`'s callers hand out.
pub fn key_object_from_bytes(bytes: &[u8], key_type: Option<&str>, key_class: Option<&str>) -> Option<Id> {
    make_key_object(Key::from_external(bytes, key_type, key_class)?)
}

/// What a `__SecKey` instance holds, borrowed for as long as the caller keeps the object.
pub fn key_item_of(object: Id) -> Option<&'static KeyItem> {
    let class = *KEY_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    unsafe { (*((object + KEY_POINTER_OFFSET) as *const *const KeyItem)).as_ref() }
}

/// The key inside a `__SecKey` instance.
pub fn key_of(object: Id) -> Option<&'static Key> {
    key_item_of(object).map(|item| &item.key)
}

/// Returns the `CFTypeID` registered for `SecKeyRef`.
pub(super) fn key_type_id() -> usize {
    KEY_TYPE_ID.get().copied().unwrap_or(0)
}

fn cleanup_key(object: Id) {
    unsafe {
        let slot = (object + KEY_POINTER_OFFSET) as *mut *mut KeyItem;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if !pointer.is_null() {
            drop(Box::from_raw(pointer));
        }
    }
}

//! Making keys and asking about them, and turning identities into what a connection presents.
//!
//! Used by `super::register`, `super::protocol_options`, `super::secure_transport`, and
//! `crate::apple::media::web::socket_stream`. Uses `super::{keys, key_algorithms, key_protection,
//! elliptic_curve, rsa, pkcs12, trust}`, `crate::apple::core_data::{collections, data, keychain_keys,
//! string}` and `crate::apple_system::{key_engine, secret_bytes, secure_channel}`.
//!
//! There is no Secure Enclave here: a key asked for in it is an ordinary key made by the system's
//! library and kept by us, as in Apple's simulator. Its private bytes are never handed to the game, but
//! they are in the app's memory and, when the key is permanent, in the app's keychain file. Only the
//! 256-bit curve is taken, and data cannot be imported into it (`errSecUnimplemented`).
//!
//! Main parts, in order: `register`, identities, what a new key is asked to be, generating,
//! `SecKeyCreateWithData`, and the calls that describe a key.

use crate::apple::core_data::{collections, data, keychain_keys, string};
use crate::apple::shared::{counted, user_check};
use crate::apple_objects::runtime::Id;
use crate::apple_system::key_engine;
use crate::apple_system::secret_bytes::SecretBytes;
use crate::apple_system::secure_channel::LocalIdentity;
use crate::loader::symbols::Registry;

use super::key_algorithms::Refusal;
use super::key_protection::Protection;
use super::keys::{key_item_of, key_of, key_type_id, make_key_item_object, Key, KeyItem};
use super::keys::{SECURE_ENCLAVE, TYPE_CURVE, TYPE_CURVE_OLD, TYPE_RSA};
use super::pkcs12::identity_parts;
use super::trust::certificate_of;
use super::{elliptic_curve, rsa};

/// `errSecUnimplemented`.
const UNIMPLEMENTED: i32 = -4;

const SMALLEST_RSA_BITS: i64 = 512;
const LARGEST_RSA_BITS: i64 = 8192;
/// The only curve the Secure Enclave holds.
const ENCLAVE_CURVE_BITS: i64 = 256;

pub(super) fn register(registry: &mut Registry) {
    registry.function("SecKeyGetTypeID", get_type_id as usize);
    registry.function("SecKeyGetBlockSize", get_block_size as usize);
    registry.function("SecKeyCreateWithData", create_with_data as usize);
    registry.function("SecKeyCreateRandomKey", create_random_key as usize);
    registry.function("SecKeyGeneratePair", generate_pair as usize);
    registry.function("SecKeyCopyPublicKey", copy_public_key as usize);
    registry.function("SecKeyCopyAttributes", copy_attributes as usize);
    registry.function(
        "SecKeyCopyExternalRepresentation",
        copy_external_representation as usize,
    );
}

/// Encodes a `SecKeyRef` private key into PKCS#8 DER for `SecureChannel::LocalIdentity`.
///
/// A connection signs with it, so it is given only when the key may be used now.
pub(crate) fn private_key_to_pkcs8_der(key_object: Id) -> Option<SecretBytes> {
    match key_item_of(key_object)?.usable().ok()? {
        Key::RsaPrivate(private_key) => Some(private_key.to_pkcs8_der()),
        Key::EcPrivate(private_key) => Some(private_key.to_pkcs8_der()),
        Key::RsaPublic(_) | Key::EcPublic(_) => None,
    }
}

/// Extracts a `LocalIdentity` from a `SecIdentityRef` and optional extra `SecCertificateRef` list.
pub fn local_identity_from_sec_identity(identity: Id, extra_certificates: &[Id]) -> Option<LocalIdentity> {
    let (leaf_id, key_id) = identity_parts(identity)?;
    let leaf_der = certificate_of(leaf_id).map(|certificate| certificate.raw.clone());
    let key_der = private_key_to_pkcs8_der(key_id);
    counted::release(leaf_id);
    counted::release(key_id);
    let mut chain = vec![leaf_der?];
    for &extra in extra_certificates {
        if let Some(certificate) = certificate_of(extra) {
            if certificate.raw != chain[0] {
                chain.push(certificate.raw.clone());
            }
        }
    }
    Some(LocalIdentity {
        certificate_chain_der: chain,
        private_key_der: key_der?,
    })
}

/// Extracts a `LocalIdentity` from Apple's `CFArrayRef` format `[SecIdentityRef, ...SecCertificateRef]`.
pub fn local_identity_from_cf_array(array: Id) -> Option<LocalIdentity> {
    if array == 0 || !collections::is_array(array) {
        return None;
    }
    let items = collections::array_items(array);
    let (&first, rest) = items.split_first()?;
    local_identity_from_sec_identity(first, rest)
}

fn is_dictionary(object: Id) -> bool {
    object != 0 && collections::is_dictionary(object)
}

fn text_named(dictionary: Id, name: &str) -> Option<String> {
    let value = collections::dictionary_named(dictionary, name);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

/// A number, which callers also give as text.
fn number_named(dictionary: Id, name: &str) -> Option<i64> {
    let value = collections::dictionary_named(dictionary, name);
    if value != 0 && collections::is_number(value) {
        Some(collections::number_as_i64(value))
    } else {
        text_named(dictionary, name)?.parse().ok()
    }
}

/// Whether the attributes ask for the Secure Enclave.
fn asks_for_enclave(dictionary: Id) -> bool {
    is_dictionary(dictionary) && text_named(dictionary, "tkid").as_deref() == Some(SECURE_ENCLAVE)
}

/// Whether one half of a new pair is to be kept (`kSecAttrIsPermanent`); its own word counts last.
fn is_kept(parameters: Id, half: &str) -> bool {
    [parameters, collections::dictionary_named(parameters, half)]
        .into_iter()
        .rfind(|&dictionary| is_dictionary(dictionary) && collections::dictionary_named(dictionary, "perm") != 0)
        .is_some_and(|dictionary| number_named(dictionary, "perm").is_some_and(|flag| flag != 0))
}

/// How one half of a new pair is protected: the shared attributes, then its own.
///
/// Apple ignores them on an ordinary key that is not kept: it is made, exported and used. An enclave
/// key and a kept key have them. One that needs its owner, who cannot be checked, is refused at once:
/// then no key is made.
fn protection_of(parameters: Id, half: &str, is_in_enclave: bool) -> Result<Protection, Refusal> {
    let mut protection = Protection {
        is_in_enclave,
        ..Protection::default()
    };
    if !is_in_enclave && !is_kept(parameters, half) {
        return Ok(protection);
    }
    protection.read_attributes(parameters).map_err(unreadable_protection)?;
    let own = collections::dictionary_named(parameters, half);
    if is_dictionary(own) {
        protection.read_attributes(own).map_err(unreadable_protection)?;
    }
    protection.check_owner().map_err(owner_not_checked)?;
    Ok(protection)
}

fn unreadable_protection(status: i32) -> Refusal {
    Refusal {
        status,
        reason: "The access control is not one.",
    }
}

fn owner_not_checked(status: i32) -> Refusal {
    Refusal {
        status,
        reason: "Nobody can be checked here, so a key that needs its owner cannot be made.",
    }
}

/// Reads what one half of a new pair is to be: the shared attributes, then its own (`private`, `public`).
fn wished(parameters: Id, half: &str, key: Key) -> KeyItem {
    let mut item = KeyItem::new(key);
    for dictionary in [parameters, collections::dictionary_named(parameters, half)] {
        if !is_dictionary(dictionary) {
            continue;
        }
        let tag = collections::dictionary_named(dictionary, "atag");
        if tag != 0 && data::is_data(tag) {
            item.application_tag = Some(data::bytes(tag));
        } else if tag != 0 && string::is_string(tag) {
            item.application_tag = Some(string::get(tag).into_bytes());
        }
        if let Some(label) = text_named(dictionary, "labl") {
            item.label = Some(label);
        }
    }
    item.is_permanent = is_kept(parameters, half);
    item
}

/// A new private key of the asked type and size.
fn new_private_key(parameters: Id) -> Result<Key, Refusal> {
    let failed = Refusal::parameter("The key could not be made.");
    let size = Refusal::parameter("This key size is missing or not supported.");
    let bits = number_named(parameters, "bsiz");
    match text_named(parameters, "type").as_deref() {
        Some(TYPE_CURVE | TYPE_CURVE_OLD) => {
            let bits = bits.and_then(|bits| usize::try_from(bits).ok()).unwrap_or(0);
            let curve = elliptic_curve::curve_for_bits(bits).ok_or(size)?;
            elliptic_curve::PrivateKey::generate(curve)
                .map(Key::EcPrivate)
                .ok_or(failed)
        }
        Some(TYPE_RSA) => {
            let Some(bits) = bits else {
                return Err(size);
            };
            if !(SMALLEST_RSA_BITS..=LARGEST_RSA_BITS).contains(&bits) || bits % 8 != 0 {
                return Err(size);
            }
            key_engine::generate_rsa(bits as usize)
                .and_then(|der| rsa::PrivateKey::from_der(&der))
                .map(|key| Key::RsaPrivate(Box::new(key)))
                .ok_or(failed)
        }
        _ => Err(Refusal::parameter("This key type is not supported.")),
    }
}

/// Makes a pair, keeping in the keychain the halves asked to be permanent.
fn new_pair(parameters: Id) -> Result<(KeyItem, KeyItem), Refusal> {
    if !is_dictionary(parameters) {
        return Err(Refusal::parameter("The key parameters are missing."));
    }
    let in_enclave =
        asks_for_enclave(parameters) || asks_for_enclave(collections::dictionary_named(parameters, "private"));
    if in_enclave {
        let is_curve = matches!(
            text_named(parameters, "type").as_deref(),
            Some(TYPE_CURVE | TYPE_CURVE_OLD)
        );
        if !is_curve || number_named(parameters, "bsiz") != Some(ENCLAVE_CURVE_BITS) {
            return Err(Refusal::parameter(
                "The Secure Enclave holds only 256-bit elliptic-curve keys.",
            ));
        }
    }
    // One call: both halves that ask the same are passed together.
    let (private_protection, public_protection) = user_check::with_asking(Default::default(), || {
        Ok((
            protection_of(parameters, "private", in_enclave)?,
            protection_of(parameters, "public", false)?,
        ))
    })?;
    let private = new_private_key(parameters)?;
    let public = private.public_key();
    let mut private = wished(parameters, "private", private);
    private.protection = private_protection;
    let mut public = wished(parameters, "public", public);
    public.protection = public_protection;
    let kept: Vec<&KeyItem> = [&private, &public]
        .into_iter()
        .filter(|item| item.is_permanent)
        .collect();
    // In one step: a pair is never left half kept.
    keychain_keys::store(&kept).map_err(|status| Refusal {
        status,
        reason: "The keys could not be kept in the keychain.",
    })?;
    Ok((private, public))
}

/// Puts a key into a new object, reporting when that fails.
fn object_of(result: Result<KeyItem, Refusal>, error_out: *mut Id) -> Id {
    match result.and_then(|item| make_key_item_object(item).ok_or(Refusal::parameter("No key object."))) {
        Ok(object) => object,
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

extern "C" fn create_random_key(parameters: Id, error_out: *mut Id) -> Id {
    // Apple gives no key and no error object when the type is not said at all.
    if is_dictionary(parameters) && collections::dictionary_named(parameters, "type") == 0 {
        return 0;
    }
    object_of(new_pair(parameters).map(|(private, _)| private), error_out)
}

extern "C" fn generate_pair(parameters: Id, public_out: *mut Id, private_out: *mut Id) -> i32 {
    let (private, public) = match new_pair(parameters) {
        Ok(pair) => pair,
        Err(refusal) => return refusal.status,
    };
    for (item, out) in [(private, private_out), (public, public_out)] {
        if !out.is_null() {
            unsafe { *out = object_of(Ok(item), std::ptr::null_mut()) };
        }
    }
    super::SUCCESS
}

fn key_from_data(key_data: Id, attributes: Id) -> Result<KeyItem, Refusal> {
    if key_data == 0 || !data::is_data(key_data) || !is_dictionary(attributes) {
        return Err(Refusal::parameter("Key data and attributes were expected."));
    }
    if asks_for_enclave(attributes) {
        return Err(Refusal {
            status: UNIMPLEMENTED,
            reason: "Keys cannot be imported into the Secure Enclave.",
        });
    }
    let key_type = text_named(attributes, "type").ok_or(Refusal::parameter("The key type is missing."))?;
    let key_class = text_named(attributes, "kcls").ok_or(Refusal::parameter("The key class is missing."))?;
    let bytes = SecretBytes::from_vector(data::bytes(key_data));
    let key = Key::from_external(&bytes, Some(&key_type), Some(&key_class))
        .ok_or(Refusal::parameter("The data is not a key of this type and class."))?;
    // An imported key is an ordinary key that is not kept, so Apple ignores any protection asked for it.
    Ok(KeyItem::new(key))
}

extern "C" fn create_with_data(key_data: Id, attributes: Id, error_out: *mut Id) -> Id {
    object_of(key_from_data(key_data, attributes), error_out)
}

extern "C" fn get_type_id() -> usize {
    key_type_id()
}

extern "C" fn get_block_size(key: Id) -> usize {
    key_of(key).map_or(0, Key::block_size)
}

extern "C" fn copy_public_key(key: Id) -> Id {
    let Some(item) = key_item_of(key) else {
        return 0;
    };
    let mut public = KeyItem::new(item.key.public_key());
    public.label.clone_from(&item.label);
    public.application_tag.clone_from(&item.application_tag);
    make_key_item_object(public).unwrap_or(0)
}

/// The key's attributes, with its bytes only when they may be exported.
extern "C" fn copy_attributes(key: Id) -> Id {
    let Some(item) = key_item_of(key) else {
        return 0;
    };
    let bytes = item.exported().ok();
    let pair = bytes.map(|bytes| (string::make("v_Data"), data::make(&bytes)));
    keychain_keys::dictionary_of(item.attributes(), pair)
}

extern "C" fn copy_external_representation(key: Id, error_out: *mut Id) -> Id {
    let bytes = key_item_of(key)
        .ok_or(Refusal::parameter("This is not a key."))
        .and_then(KeyItem::exported);
    match bytes {
        Ok(bytes) => data::make(&bytes),
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

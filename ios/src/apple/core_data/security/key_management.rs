//! Key generation, public-key extraction, attributes, external export, and identity bridging.
//!
//! Used by `super::register`, `super::protocol_options`, `super::secure_transport`, and
//! `crate::apple::media::web::socket_stream` to expose `SecKeyGetTypeID`, `SecKeyCopyPublicKey`,
//! `SecKeyCopyAttributes`, `SecKeyCreateRandomKey`, and `SecKeyCopyExternalRepresentation`, plus
//! `LocalIdentity` extraction from `SecIdentityRef` and `CFArrayRef` certificate lists.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, `crate::apple_system::secure_channel`,
//! `crate::loader::symbols`, and `super::{elliptic_curve, fill_random, keys, pkcs12, rsa, trust}`.
//!
//! Main parts, in order: attribute constants, `register`, Rust key/identity conversion helpers,
//! and exported `SecKey*` C entry points.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::secure_channel::{self, LocalIdentity};
use crate::loader::symbols::Registry;

use super::keys::{key_of, key_type_id, make_key_object, Key};
use super::pkcs12::identity_parts;
use super::trust::certificate_of;
use super::{elliptic_curve, fill_random, rsa, set_cf_error, PARAM_ERROR};

const KEY_TYPE_RSA: &str = "42";
const KEY_TYPE_EC_PRIME_RANDOM: &str = "73";
const KEY_TYPE_EC_LEGACY: &str = "43";
const KEY_CLASS_PUBLIC: &str = "0";
const KEY_CLASS_PRIVATE: &str = "1";

const MIN_RSA_BITS: usize = 1024;
const MAX_RSA_BITS: usize = 8192;

/// Registers `SecKeyGetTypeID`, `SecKeyCopyPublicKey`, `SecKeyCopyAttributes`,
/// `SecKeyCreateRandomKey`, and `SecKeyCopyExternalRepresentation`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("SecKeyGetTypeID", sec_key_get_type_id as usize);
    registry.function("SecKeyCopyPublicKey", sec_key_copy_public_key as usize);
    registry.function("SecKeyCopyAttributes", sec_key_copy_attributes as usize);
    registry.function("SecKeyCreateRandomKey", sec_key_create_random_key as usize);
    registry.function(
        "SecKeyCopyExternalRepresentation",
        sec_key_copy_external_representation as usize,
    );
}

/// Encodes a `SecKeyRef` private key into PKCS#8 DER for `SecureChannel::LocalIdentity`.
pub fn private_key_to_pkcs8_der(key_object: Id) -> Option<Vec<u8>> {
    match key_of(key_object)? {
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

extern "C" fn sec_key_get_type_id() -> usize {
    key_type_id()
}

extern "C" fn sec_key_copy_public_key(key: Id) -> Id {
    let Some(parsed) = key_of(key) else {
        return 0;
    };
    let public = match parsed {
        Key::RsaPrivate(private_key) => Key::RsaPublic(private_key.public.clone()),
        Key::RsaPublic(public_key) => Key::RsaPublic(public_key.clone()),
        Key::EcPrivate(private_key) => Key::EcPublic(private_key.public.clone()),
        Key::EcPublic(public_key) => Key::EcPublic(public_key.clone()),
    };
    make_key_object(public).unwrap_or(0)
}

extern "C" fn sec_key_copy_attributes(key: Id) -> Id {
    let Some(parsed) = key_of(key) else {
        return 0;
    };
    let (key_type, key_class, can_sign, can_verify, can_encrypt, can_decrypt) = match parsed {
        Key::RsaPublic(_) => (KEY_TYPE_RSA, KEY_CLASS_PUBLIC, false, true, true, false),
        Key::RsaPrivate(_) => (KEY_TYPE_RSA, KEY_CLASS_PRIVATE, true, false, false, true),
        Key::EcPublic(_) => (KEY_TYPE_EC_PRIME_RANDOM, KEY_CLASS_PUBLIC, false, true, false, false),
        Key::EcPrivate(_) => (KEY_TYPE_EC_PRIME_RANDOM, KEY_CLASS_PRIVATE, true, false, false, false),
    };
    let bits = parsed.bits() as i64;
    let block_size = parsed.block_size() as i64;
    let type_object = string::make(key_type);
    let class_object = string::make(key_class);
    let bits_object = collections::number_int(bits);
    let effective_bits_object = collections::number_int(bits);
    let block_object = collections::number_int(block_size);
    let sign_object = collections::number_bool(can_sign);
    let verify_object = collections::number_bool(can_verify);
    let encrypt_object = collections::number_bool(can_encrypt);
    let decrypt_object = collections::number_bool(can_decrypt);
    let permanent_object = collections::number_bool(false);

    let pairs = [
        (string::make("type"), type_object),
        (string::make("kcls"), class_object),
        (string::make("bsiz"), bits_object),
        (string::make("esiz"), effective_bits_object),
        (string::make("blks"), block_object),
        (string::make("sign"), sign_object),
        (string::make("vrfy"), verify_object),
        (string::make("encr"), encrypt_object),
        (string::make("decr"), decrypt_object),
        (string::make("perm"), permanent_object),
    ];
    let dictionary = collections::dictionary_from(&pairs);
    for (key_string, value_object) in pairs {
        counted::release(key_string);
        counted::release(value_object);
    }
    dictionary
}

extern "C" fn sec_key_create_random_key(parameters: Id, error_out: *mut Id) -> Id {
    if parameters == 0 || !collections::is_dictionary(parameters) {
        set_cf_error(error_out, PARAM_ERROR, "Invalid key generation parameters");
        return 0;
    }
    let key_type = read_string_attribute(parameters, "type");
    let key_bits = read_integer_attribute(parameters, "bsiz").unwrap_or(0) as usize;
    let generated = match key_type.as_deref() {
        Some(KEY_TYPE_EC_PRIME_RANDOM | KEY_TYPE_EC_LEGACY) => {
            let bits = if key_bits == 0 { 256 } else { key_bits };
            let Some(curve) = elliptic_curve::curve_for_bits(bits) else {
                set_cf_error(error_out, PARAM_ERROR, "Unsupported EC key size");
                return 0;
            };
            elliptic_curve::PrivateKey::generate(curve, fill_random).map(Key::EcPrivate)
        }
        Some(KEY_TYPE_RSA) => {
            let bits = if key_bits == 0 { 2048 } else { key_bits };
            if !(MIN_RSA_BITS..=MAX_RSA_BITS).contains(&bits) || bits % 8 != 0 {
                set_cf_error(error_out, PARAM_ERROR, "Unsupported RSA key size");
                return 0;
            }
            secure_channel::generate_rsa_private_key_der(bits)
                .and_then(|der| rsa::PrivateKey::from_der(&der))
                .map(|key| Key::RsaPrivate(Box::new(key)))
        }
        _ => {
            set_cf_error(error_out, PARAM_ERROR, "Unsupported key type");
            return 0;
        }
    };
    let Some(key) = generated else {
        set_cf_error(error_out, PARAM_ERROR, "Key generation failed");
        return 0;
    };
    match make_key_object(key) {
        Some(object) => object,
        None => {
            set_cf_error(error_out, PARAM_ERROR, "Failed to allocate key object");
            0
        }
    }
}

extern "C" fn sec_key_copy_external_representation(key: Id, error_out: *mut Id) -> Id {
    let Some(parsed) = key_of(key) else {
        set_cf_error(error_out, PARAM_ERROR, "Invalid SecKeyRef");
        return 0;
    };
    let bytes = match parsed {
        Key::RsaPublic(public_key) => public_key.to_der(),
        Key::RsaPrivate(private_key) => private_key.to_pkcs1_der(),
        Key::EcPublic(public_key) => public_key.encoded.clone(),
        Key::EcPrivate(private_key) => private_key.to_x963(),
    };
    data::make(&bytes)
}

fn read_string_attribute(dictionary: Id, name: &str) -> Option<String> {
    let value = collections::dictionary_named(dictionary, name);
    if value != 0 && string::is_string(value) {
        Some(string::get(value))
    } else {
        None
    }
}

fn read_integer_attribute(dictionary: Id, name: &str) -> Option<i64> {
    let value = collections::dictionary_named(dictionary, name);
    if value != 0 && collections::is_number(value) {
        Some(collections::number_as_i64(value))
    } else {
        None
    }
}

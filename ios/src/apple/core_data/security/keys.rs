//! `SecKeyRef` lifecycle and RSA/EC encryption, decryption, signing, and verification C APIs.
//!
//! Used by `super::register`, `super::trust` (`SecTrustCopyPublicKey`), `super::pkcs12`,
//! `crate::apple::core_data::keychain`, and `crate::apple::core_data::security_key`.
//!
//! Uses `crate::apple::core_data::{collections, crypto, data, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols`, and `super::{elliptic_curve, fill_random, rsa, rsa_padding,
//! set_cf_error}`.
//!
//! Main parts, in order: padding/algorithm constants, `Key` enum and class slot, public Rust
//! constructors and registration, C entry points (`SecKeyCreateWithData`, `SecKeyEncrypt`,
//! `SecKeyDecrypt`, `SecKeyRawSign`, `SecKeyRawVerify`, `SecKeyVerifySignature`,
//! `SecKeyGetBlockSize`), and private algorithm/padding helpers.

use std::sync::OnceLock;

use crate::apple::core_data::crypto::Hash;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};

use super::{
    elliptic_curve, fill_random, rsa, rsa_padding, set_cf_error, BUFFER_TOO_SMALL, PARAM_ERROR, SSL_CRYPTO, SUCCESS,
    VERIFY_FAILED,
};

/// `SecPadding` values.
const PADDING_NONE: u32 = 0;
const PADDING_PKCS1: u32 = 1;
const PADDING_OAEP: u32 = 2;
const PADDING_SIG_RAW: u32 = 0x4000;
const PADDING_PKCS1_MD2: u32 = 0x8000;
const PADDING_PKCS1_MD5: u32 = 0x8001;
const PADDING_PKCS1_SHA1: u32 = 0x8002;
const PADDING_PKCS1_SHA224: u32 = 0x8003;
const PADDING_PKCS1_SHA256: u32 = 0x8004;
const PADDING_PKCS1_SHA384: u32 = 0x8005;
const PADDING_PKCS1_SHA512: u32 = 0x8006;

const KEY_INSTANCE_SIZE: usize = 16;
const KEY_POINTER_OFFSET: usize = 8;

/// Apple's `SecKeyAlgorithm` string for RSA-PSS SHA-256 over a full message.
const ALG_RSA_MESSAGE_PSS_SHA256: &str = "algid:sign:RSA:message-PSS:SHA256:SHA256:32";

static KEY_CLASS: OnceLock<Class> = OnceLock::new();
static KEY_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// A live RSA or EC public/private key stored inside a `__SecKey` instance.
pub enum Key {
    RsaPublic(rsa::PublicKey),
    RsaPrivate(Box<rsa::PrivateKey>),
    EcPublic(elliptic_curve::PublicKey),
    EcPrivate(elliptic_curve::PrivateKey),
}

impl Key {
    /// Block size reported by `SecKeyGetBlockSize`: modulus bytes for RSA, coordinate bytes for EC.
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
}

/// Registers `__SecKey`, `kSecKeyAlgorithmRSASignatureMessagePSSSHA256`, and all `SecKey*` functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("__SecKey", "NSObject", KEY_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = KEY_CLASS.set(class);
    let _ = KEY_TYPE_ID.set(type_id);
    registry.data(
        "kSecKeyAlgorithmRSASignatureMessagePSSSHA256",
        leak(string::make(ALG_RSA_MESSAGE_PSS_SHA256)),
    );
    registry.function("SecKeyCreateWithData", sec_key_create_with_data as usize);
    registry.function("SecKeyEncrypt", sec_key_encrypt as usize);
    registry.function("SecKeyDecrypt", sec_key_decrypt as usize);
    registry.function("SecKeyRawSign", sec_key_raw_sign as usize);
    registry.function("SecKeyRawVerify", sec_key_raw_verify as usize);
    registry.function("SecKeyVerifySignature", sec_key_verify_signature as usize);
    registry.function("SecKeyGetBlockSize", sec_key_get_block_size as usize);
}

/// Allocates a reference-counted `SecKeyRef` wrapping `key`.
pub fn make_key_object(key: Key) -> Option<Id> {
    let class = *KEY_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    unsafe { *((object + KEY_POINTER_OFFSET) as *mut *mut Key) = Box::into_raw(Box::new(key)) };
    counted::track(object, cleanup_key);
    Some(object)
}

/// Builds a `SecKeyRef` from DER RSA public/private or X9.63 EC bytes stored in the keychain.
pub fn key_object_from_bytes(bytes: &[u8], key_type: Option<&str>, key_class: Option<&str>) -> Option<Id> {
    let parsed = match (key_type, key_class) {
        (Some("42"), Some("1")) => Key::RsaPrivate(Box::new(rsa::PrivateKey::from_der(bytes)?)),
        (Some("42"), _) => Key::RsaPublic(rsa::PublicKey::from_der(bytes)?),
        (Some("43" | "73"), Some("1")) => Key::EcPrivate(
            elliptic_curve::PrivateKey::from_x963(bytes).or_else(|| elliptic_curve::PrivateKey::from_der(bytes))?,
        ),
        (Some("43" | "73"), _) => Key::EcPublic(
            elliptic_curve::PublicKey::from_x963(bytes).or_else(|| elliptic_curve::PublicKey::from_spki(bytes))?,
        ),
        (None, Some("1")) => rsa::PrivateKey::from_der(bytes)
            .map(|key| Key::RsaPrivate(Box::new(key)))
            .or_else(|| elliptic_curve::PrivateKey::from_x963(bytes).map(Key::EcPrivate))
            .or_else(|| elliptic_curve::PrivateKey::from_der(bytes).map(Key::EcPrivate))?,
        _ => rsa::PublicKey::from_der(bytes)
            .map(Key::RsaPublic)
            .or_else(|| elliptic_curve::PublicKey::from_x963(bytes).map(Key::EcPublic))
            .or_else(|| elliptic_curve::PublicKey::from_spki(bytes).map(Key::EcPublic))?,
    };
    make_key_object(parsed)
}

/// Extracts a borrowed `Key` from a `__SecKey` instance.
pub fn key_of(object: Id) -> Option<&'static Key> {
    let class = *KEY_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    unsafe { (*((object + KEY_POINTER_OFFSET) as *const *const Key)).as_ref() }
}

/// Returns the `CFTypeID` registered for `SecKeyRef`.
pub(super) fn key_type_id() -> usize {
    KEY_TYPE_ID.get().copied().unwrap_or(0)
}

/// Verifies a raw RSA or ECDSA signature (`SecKeyRawVerify`).
pub extern "C" fn sec_key_raw_verify(
    key: Id,
    padding: u32,
    signed_data: *const u8,
    signed_data_length: usize,
    signature: *const u8,
    signature_length: usize,
) -> i32 {
    let Some(key) = key_of(key) else {
        return PARAM_ERROR;
    };
    if (signed_data.is_null() && signed_data_length != 0) || signature.is_null() {
        return PARAM_ERROR;
    }
    let message = if signed_data_length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(signed_data, signed_data_length) }
    };
    let signature = unsafe { std::slice::from_raw_parts(signature, signature_length) };
    match key {
        Key::RsaPublic(public_key) => rsa_raw_verify(public_key, padding, message, signature),
        Key::EcPublic(public_key) => match padding {
            PADDING_SIG_RAW => {
                if public_key.verify_raw(message, signature) {
                    SUCCESS
                } else {
                    SSL_CRYPTO
                }
            }
            PADDING_NONE | PADDING_PKCS1 => {
                if public_key.verify(message, signature) {
                    SUCCESS
                } else {
                    SSL_CRYPTO
                }
            }
            _ => PARAM_ERROR,
        },
        _ => PARAM_ERROR,
    }
}

/// Creates a `SecKeyRef` from external key bytes and attributes (`SecKeyCreateWithData`).
extern "C" fn sec_key_create_with_data(key_data: Id, attributes: Id, error_out: *mut Id) -> Id {
    if key_data == 0 || !data::is_data(key_data) || attributes == 0 || !collections::is_dictionary(attributes) {
        set_cf_error(error_out, PARAM_ERROR, "Invalid key data or attributes");
        return 0;
    }
    let raw = data::bytes(key_data);
    let key_type = attribute_string(attributes, "type");
    let key_class = attribute_string(attributes, "kcls");
    let parsed = match (key_type.as_deref(), key_class.as_deref()) {
        (Some("42"), Some("0")) => rsa::PublicKey::from_der(&raw).map(Key::RsaPublic),
        (Some("42"), Some("1")) => rsa::PrivateKey::from_der(&raw).map(|key| Key::RsaPrivate(Box::new(key))),
        (Some("43" | "73"), Some("0")) => elliptic_curve::PublicKey::from_x963(&raw)
            .or_else(|| elliptic_curve::PublicKey::from_spki(&raw))
            .map(Key::EcPublic),
        (Some("43" | "73"), Some("1")) => elliptic_curve::PrivateKey::from_x963(&raw)
            .or_else(|| elliptic_curve::PrivateKey::from_der(&raw))
            .map(Key::EcPrivate),
        _ => None,
    };
    let Some(key) = parsed else {
        set_cf_error(error_out, PARAM_ERROR, "Unable to parse key data");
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

/// Encrypts a single block with an RSA public key (`SecKeyEncrypt`).
extern "C" fn sec_key_encrypt(
    key: Id,
    padding: u32,
    plain_text: *const u8,
    plain_text_length: usize,
    cipher_text: *mut u8,
    cipher_text_length: *mut usize,
) -> i32 {
    let Some(Key::RsaPublic(public_key)) = key_of(key) else {
        return PARAM_ERROR;
    };
    if (plain_text.is_null() && plain_text_length != 0) || cipher_text.is_null() || cipher_text_length.is_null() {
        return PARAM_ERROR;
    }
    let block_size = public_key.block_size();
    let available = unsafe { *cipher_text_length };
    if available < block_size {
        return BUFFER_TOO_SMALL;
    }
    let plain = if plain_text_length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(plain_text, plain_text_length) }
    };
    let block = match padding {
        PADDING_NONE => {
            if plain.len() > block_size {
                return PARAM_ERROR;
            }
            let mut padded = vec![0u8; block_size - plain.len()];
            padded.extend_from_slice(plain);
            padded
        }
        PADDING_PKCS1 => match rsa_padding::encryption_block(plain, block_size, fill_random) {
            Some(block) => block,
            None => return PARAM_ERROR,
        },
        PADDING_OAEP => match rsa_padding::oaep_block(plain, block_size, fill_random) {
            Some(block) => block,
            None => return PARAM_ERROR,
        },
        _ => return PARAM_ERROR,
    };
    let Some(encrypted) = public_key.raw(&block) else {
        return PARAM_ERROR;
    };
    unsafe {
        std::ptr::copy_nonoverlapping(encrypted.as_ptr(), cipher_text, encrypted.len());
        *cipher_text_length = encrypted.len();
    }
    SUCCESS
}

/// Decrypts a single block with an RSA private key (`SecKeyDecrypt`).
extern "C" fn sec_key_decrypt(
    key: Id,
    padding: u32,
    cipher_text: *const u8,
    cipher_text_length: usize,
    plain_text: *mut u8,
    plain_text_length: *mut usize,
) -> i32 {
    let Some(Key::RsaPrivate(private_key)) = key_of(key) else {
        return PARAM_ERROR;
    };
    if cipher_text.is_null() || plain_text.is_null() || plain_text_length.is_null() {
        return PARAM_ERROR;
    }
    let block_size = private_key.public.block_size();
    if cipher_text_length != block_size {
        return PARAM_ERROR;
    }
    let cipher = unsafe { std::slice::from_raw_parts(cipher_text, cipher_text_length) };
    let Some(raw) = private_key.raw(cipher) else {
        return PARAM_ERROR;
    };
    let output = match padding {
        PADDING_NONE => raw,
        PADDING_PKCS1 => match rsa_padding::open_encryption_block(&raw) {
            Some(plain) => plain,
            None => return PARAM_ERROR,
        },
        PADDING_OAEP => match rsa_padding::open_oaep_block(&raw) {
            Some(plain) => plain,
            None => return PARAM_ERROR,
        },
        _ => return PARAM_ERROR,
    };
    let available = unsafe { *plain_text_length };
    if available < output.len() {
        return BUFFER_TOO_SMALL;
    }
    unsafe {
        if !output.is_empty() {
            std::ptr::copy_nonoverlapping(output.as_ptr(), plain_text, output.len());
        }
        *plain_text_length = output.len();
    }
    SUCCESS
}

/// Signs raw data or a digest with an RSA or EC private key (`SecKeyRawSign`).
extern "C" fn sec_key_raw_sign(
    key: Id,
    padding: u32,
    data_to_sign: *const u8,
    data_to_sign_length: usize,
    signature_out: *mut u8,
    signature_length: *mut usize,
) -> i32 {
    let Some(key) = key_of(key) else {
        return PARAM_ERROR;
    };
    if (data_to_sign.is_null() && data_to_sign_length != 0) || signature_out.is_null() || signature_length.is_null() {
        return PARAM_ERROR;
    }
    let input = if data_to_sign_length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data_to_sign, data_to_sign_length) }
    };
    let signature = match key {
        Key::RsaPrivate(private_key) => {
            let block_size = private_key.public.block_size();
            let block = match rsa_sign_block(padding, input, block_size) {
                Ok(block) => block,
                Err(status) => return status,
            };
            match private_key.raw(&block) {
                Some(signed) => signed,
                None => return PARAM_ERROR,
            }
        }
        Key::EcPrivate(private_key) => match padding {
            PADDING_SIG_RAW => match private_key.sign_raw(input, fill_random) {
                Some(signed) => signed,
                None => return PARAM_ERROR,
            },
            PADDING_NONE | PADDING_PKCS1 => match private_key.sign(input, fill_random) {
                Some(signed) => signed,
                None => return PARAM_ERROR,
            },
            _ => return PARAM_ERROR,
        },
        _ => return PARAM_ERROR,
    };
    let available = unsafe { *signature_length };
    if available < signature.len() {
        return BUFFER_TOO_SMALL;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(signature.as_ptr(), signature_out, signature.len());
        *signature_length = signature.len();
    }
    SUCCESS
}

/// Verifies a signature against `key` using a `SecKeyAlgorithm` (`SecKeyVerifySignature`).
extern "C" fn sec_key_verify_signature(
    key: Id,
    algorithm: Id,
    signed_data: Id,
    signature: Id,
    error_out: *mut Id,
) -> u8 {
    let Some(key) = key_of(key) else {
        set_cf_error(error_out, PARAM_ERROR, "Invalid SecKeyRef");
        return 0;
    };
    if algorithm == 0
        || !string::is_string(algorithm)
        || signed_data == 0
        || !data::is_data(signed_data)
        || signature == 0
        || !data::is_data(signature)
    {
        set_cf_error(error_out, PARAM_ERROR, "Invalid verification parameters");
        return 0;
    }
    let algorithm_name = string::get(algorithm);
    let message = data::bytes(signed_data);
    let signature_bytes = data::bytes(signature);
    match verify_with_algorithm(key, &algorithm_name, &message, &signature_bytes) {
        Ok(true) => 1,
        Ok(false) => {
            set_cf_error(error_out, VERIFY_FAILED, "Signature verification failed");
            0
        }
        Err(status) => {
            set_cf_error(error_out, status, "Unsupported key or algorithm");
            0
        }
    }
}

extern "C" fn sec_key_get_block_size(key: Id) -> usize {
    key_of(key).map_or(0, Key::block_size)
}

fn cleanup_key(object: Id) {
    unsafe {
        let slot = (object + KEY_POINTER_OFFSET) as *mut *mut Key;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if !pointer.is_null() {
            drop(Box::from_raw(pointer));
        }
    }
}

fn attribute_string(dictionary: Id, key: &str) -> Option<String> {
    let value = collections::dictionary_named(dictionary, key);
    if value != 0 && string::is_string(value) {
        Some(string::get(value))
    } else {
        None
    }
}

fn rsa_raw_verify(public_key: &rsa::PublicKey, padding: u32, message: &[u8], signature: &[u8]) -> i32 {
    let block_size = public_key.block_size();
    if signature.len() != block_size {
        return SSL_CRYPTO;
    }
    let Some(opened) = public_key.raw(signature) else {
        return SSL_CRYPTO;
    };
    if padding == PADDING_NONE || padding == PADDING_SIG_RAW {
        if message.len() > block_size {
            return PARAM_ERROR;
        }
        let mut expected = vec![0u8; block_size - message.len()];
        expected.extend_from_slice(message);
        return if expected == opened { SUCCESS } else { SSL_CRYPTO };
    }
    let expected = match rsa_sign_block(padding, message, block_size) {
        Ok(block) => block,
        Err(status) => return status,
    };
    if expected == opened {
        SUCCESS
    } else {
        SSL_CRYPTO
    }
}

fn rsa_sign_block(padding: u32, message: &[u8], block_size: usize) -> Result<Vec<u8>, i32> {
    if padding == PADDING_NONE || padding == PADDING_SIG_RAW {
        if message.len() > block_size {
            return Err(PARAM_ERROR);
        }
        let mut block = vec![0u8; block_size - message.len()];
        block.extend_from_slice(message);
        return Ok(block);
    }
    let content = match padding {
        PADDING_PKCS1 => message.to_vec(),
        PADDING_PKCS1_MD2 => {
            if message.len() != 16 {
                return Err(PARAM_ERROR);
            }
            [rsa_padding::MD2_PREFIX, message].concat()
        }
        PADDING_PKCS1_MD5 => {
            if message.len() != 16 {
                return Err(PARAM_ERROR);
            }
            [rsa_padding::MD5_PREFIX, message].concat()
        }
        PADDING_PKCS1_SHA1 => hashed_digest_info(Hash::Sha1, message)?,
        PADDING_PKCS1_SHA224 => hashed_digest_info(Hash::Sha224, message)?,
        PADDING_PKCS1_SHA256 => hashed_digest_info(Hash::Sha256, message)?,
        PADDING_PKCS1_SHA384 => hashed_digest_info(Hash::Sha384, message)?,
        PADDING_PKCS1_SHA512 => hashed_digest_info(Hash::Sha512, message)?,
        _ => return Err(PARAM_ERROR),
    };
    rsa_padding::signature_block(&content, block_size).ok_or(PARAM_ERROR)
}

fn hashed_digest_info(hash: Hash, digest: &[u8]) -> Result<Vec<u8>, i32> {
    if digest.len() != hash.length() {
        return Err(PARAM_ERROR);
    }
    Ok(rsa_padding::digest_info(hash, digest))
}

fn verify_with_algorithm(key: &Key, algorithm: &str, data: &[u8], signature: &[u8]) -> Result<bool, i32> {
    let rest = algorithm.strip_prefix("algid:sign:").ok_or(PARAM_ERROR)?;
    if let Some(rsa_part) = rest.strip_prefix("RSA:") {
        let Key::RsaPublic(public_key) = key else {
            return Err(PARAM_ERROR);
        };
        return verify_rsa_algorithm(public_key, rsa_part, data, signature);
    }
    if let Some(ec_part) = rest.strip_prefix("ECDSA:") {
        let Key::EcPublic(public_key) = key else {
            return Err(PARAM_ERROR);
        };
        return verify_ecdsa_algorithm(public_key, ec_part, data, signature);
    }
    Err(PARAM_ERROR)
}

fn verify_rsa_algorithm(public_key: &rsa::PublicKey, spec: &str, data: &[u8], signature: &[u8]) -> Result<bool, i32> {
    if spec == "raw" {
        if signature.len() != public_key.block_size() || data.len() != public_key.block_size() {
            return Ok(false);
        }
        return Ok(public_key.raw(signature).as_deref() == Some(data));
    }
    if spec == "digest-PKCS1v15" {
        return Ok(rsa_raw_verify(public_key, PADDING_PKCS1, data, signature) == SUCCESS);
    }
    if let Some(hash_name) = spec.strip_prefix("digest-PKCS1v15:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        if data.len() != hash.length() {
            return Err(PARAM_ERROR);
        }
        return Ok(verify_rsa_pkcs1_digest(public_key, hash, data, signature));
    }
    if let Some(hash_name) = spec.strip_prefix("message-PKCS1v15:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        let digest = hash.digest(data);
        return Ok(verify_rsa_pkcs1_digest(public_key, hash, &digest, signature));
    }
    // Such a name goes on with the same hash and its length ("SHA256:SHA256:32").
    if let Some(names) = spec.strip_prefix("digest-PSS:") {
        let hash = names.split(':').next().and_then(parse_hash_name).ok_or(PARAM_ERROR)?;
        if data.len() != hash.length() {
            return Err(PARAM_ERROR);
        }
        return Ok(verify_rsa_pss_digest(public_key, hash, data, signature));
    }
    if let Some(names) = spec.strip_prefix("message-PSS:") {
        let hash = names.split(':').next().and_then(parse_hash_name).ok_or(PARAM_ERROR)?;
        let digest = hash.digest(data);
        return Ok(verify_rsa_pss_digest(public_key, hash, &digest, signature));
    }
    Err(PARAM_ERROR)
}

fn verify_rsa_pkcs1_digest(public_key: &rsa::PublicKey, hash: Hash, digest: &[u8], signature: &[u8]) -> bool {
    if signature.len() != public_key.block_size() {
        return false;
    }
    let Some(opened) = public_key.raw(signature) else {
        return false;
    };
    let info = rsa_padding::digest_info(hash, digest);
    let Some(expected) = rsa_padding::signature_block(&info, public_key.block_size()) else {
        return false;
    };
    opened == expected
}

fn verify_rsa_pss_digest(public_key: &rsa::PublicKey, hash: Hash, digest: &[u8], signature: &[u8]) -> bool {
    if signature.len() != public_key.block_size() {
        return false;
    }
    let Some(opened) = public_key.raw(signature) else {
        return false;
    };
    rsa_padding::pss_matches(hash, digest, &opened, public_key.bits(), hash.length())
}

fn verify_ecdsa_algorithm(
    public_key: &elliptic_curve::PublicKey,
    spec: &str,
    data: &[u8],
    signature: &[u8],
) -> Result<bool, i32> {
    if spec == "digest-RFC4754" {
        return Ok(public_key.verify_raw(data, signature));
    }
    if let Some(hash_name) = spec.strip_prefix("digest-RFC4754:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        if data.len() != hash.length() {
            return Err(PARAM_ERROR);
        }
        return Ok(public_key.verify_raw(data, signature));
    }
    if let Some(hash_name) = spec.strip_prefix("message-RFC4754:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        let digest = hash.digest(data);
        return Ok(public_key.verify_raw(&digest, signature));
    }
    if spec == "digest-X962" {
        return Ok(public_key.verify(data, signature));
    }
    if let Some(hash_name) = spec.strip_prefix("digest-X962:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        if data.len() != hash.length() {
            return Err(PARAM_ERROR);
        }
        return Ok(public_key.verify(data, signature));
    }
    if let Some(hash_name) = spec.strip_prefix("message-X962:") {
        let hash = parse_hash_name(hash_name).ok_or(PARAM_ERROR)?;
        let digest = hash.digest(data);
        return Ok(public_key.verify(&digest, signature));
    }
    Err(PARAM_ERROR)
}

fn parse_hash_name(name: &str) -> Option<Hash> {
    match name {
        "SHA1" => Some(Hash::Sha1),
        "SHA224" => Some(Hash::Sha224),
        "SHA256" => Some(Hash::Sha256),
        "SHA384" => Some(Hash::Sha384),
        "SHA512" => Some(Hash::Sha512),
        _ => None,
    }
}

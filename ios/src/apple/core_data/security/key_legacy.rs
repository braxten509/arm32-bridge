//! The older key calls, which name a `SecPadding` and fill the caller's buffer.
//!
//! They are `SecKeyRawSign`, `SecKeyRawVerify`, `SecKeyEncrypt` and `SecKeyDecrypt`.
//!
//! Used by `super::register` and `crate::apple::core_data::security_key`. Uses `super::{key_algorithms,
//! key_signing, key_encryption, keys, rsa_padding, der}`. A private key is used only when its
//! protection lets it.
//!
//! Main parts, in order: `SecPadding` values, `register`, what a padding means, and the four calls.

use crate::apple::core_data::crypto::Hash;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::key_algorithms::{Refusal, Sealing, Signing};
use super::keys::{key_item_of, key_of, Key};
use super::{der, key_encryption, key_signing, rsa_padding};
use super::{PARAM_ERROR, SSL_CRYPTO, SUCCESS, VERIFY_FAILED};

const PADDING_NONE: u32 = 0;
const PADDING_PKCS1: u32 = 1;
const PADDING_OAEP: u32 = 2;
const PADDING_SIGNATURE_RAW: u32 = 0x4000;
const PADDING_PKCS1_MD2: u32 = 0x8000;
const PADDING_PKCS1_MD5: u32 = 0x8001;
const PADDING_PKCS1_SHA1: u32 = 0x8002;
const PADDING_PKCS1_SHA224: u32 = 0x8003;
const PADDING_PKCS1_SHA256: u32 = 0x8004;
const PADDING_PKCS1_SHA384: u32 = 0x8005;
const PADDING_PKCS1_SHA512: u32 = 0x8006;
/// Bytes of an MD2 or MD5 digest.
const OLD_DIGEST_BYTES: usize = 16;

pub(super) fn register(registry: &mut Registry) {
    registry.function("SecKeyRawSign", raw_sign as usize);
    registry.function("SecKeyRawVerify", sec_key_raw_verify as usize);
    registry.function("SecKeyEncrypt", encrypt as usize);
    registry.function("SecKeyDecrypt", decrypt as usize);
}

/// The signing a padding stands for with this key, and the bytes it signs.
fn signing_of(key: &Key, padding: u32, input: &[u8]) -> Result<(Signing, Vec<u8>), Refusal> {
    let hash = match padding {
        PADDING_PKCS1_SHA1 => Some(Hash::Sha1),
        PADDING_PKCS1_SHA224 => Some(Hash::Sha224),
        PADDING_PKCS1_SHA256 => Some(Hash::Sha256),
        PADDING_PKCS1_SHA384 => Some(Hash::Sha384),
        PADDING_PKCS1_SHA512 => Some(Hash::Sha512),
        _ => None,
    };
    let unknown = Refusal::parameter("The padding does not suit the key.");
    if !key.is_rsa() {
        // A curve signs the digest as it is. The padding only chooses the signature's form: the raw
        // one gives `r || s`, every other gives DER.
        let how = Signing::Curve {
            joined: padding == PADDING_SIGNATURE_RAW,
            hash: None,
            message: false,
        };
        return Ok((how, input.to_vec()));
    }
    let as_given = Signing::RsaPkcs1 { hash, message: false };
    match padding {
        PADDING_NONE => Ok((Signing::RsaRaw, input.to_vec())),
        PADDING_PKCS1 => Ok((as_given, input.to_vec())),
        PADDING_PKCS1_MD2 | PADDING_PKCS1_MD5 => {
            if input.len() != OLD_DIGEST_BYTES {
                return Err(Refusal::parameter("The digest has the wrong length."));
            }
            let prefix = if padding == PADDING_PKCS1_MD2 {
                rsa_padding::MD2_PREFIX
            } else {
                rsa_padding::MD5_PREFIX
            };
            Ok((as_given, [prefix, input].concat()))
        }
        _ if hash.is_some() => Ok((as_given, input.to_vec())),
        _ => Err(unknown),
    }
}

/// The encryption a padding stands for.
fn sealing_of(padding: u32) -> Option<Sealing> {
    match padding {
        PADDING_NONE => Some(Sealing::RsaRaw),
        PADDING_PKCS1 => Some(Sealing::RsaPkcs1),
        PADDING_OAEP => Some(Sealing::RsaOaep(Hash::Sha1)),
        _ => None,
    }
}

/// The caller's bytes; `None` for a null pointer with a length.
unsafe fn borrowed<'a>(bytes: *const u8, length: usize) -> Option<&'a [u8]> {
    if length == 0 {
        Some(&[])
    } else if bytes.is_null() {
        None
    } else {
        Some(std::slice::from_raw_parts(bytes, length))
    }
}

/// Copies a result into the caller's buffer, whose size `length` says and is told the result's.
unsafe fn hand_out(result: &[u8], out: *mut u8, length: *mut usize) -> i32 {
    if *length < result.len() {
        return PARAM_ERROR;
    }
    std::ptr::copy_nonoverlapping(result.as_ptr(), out, result.len());
    *length = result.len();
    SUCCESS
}

extern "C" fn raw_sign(
    key: Id,
    padding: u32,
    input: *const u8,
    input_length: usize,
    signature: *mut u8,
    signature_length: *mut usize,
) -> i32 {
    let (Some(item), Some(input)) = (key_item_of(key), unsafe { borrowed(input, input_length) }) else {
        return PARAM_ERROR;
    };
    if signature.is_null() || signature_length.is_null() {
        return PARAM_ERROR;
    }
    let key = match item.usable() {
        Ok(key) => key,
        Err(refusal) => return refusal.status,
    };
    match signing_of(key, padding, input).and_then(|(how, bytes)| key_signing::sign(key, how, &bytes)) {
        Ok(made) => unsafe { hand_out(&made, signature, signature_length) },
        Err(refusal) => refusal.status,
    }
}

/// Verifies a signature the old way; a signature that does not fit answers `errSSLCrypto`.
pub extern "C" fn sec_key_raw_verify(
    key: Id,
    padding: u32,
    signed_data: *const u8,
    signed_data_length: usize,
    signature: *const u8,
    signature_length: usize,
) -> i32 {
    let signed = unsafe { borrowed(signed_data, signed_data_length) };
    let (Some(key), Some(signed)) = (key_of(key), signed) else {
        return PARAM_ERROR;
    };
    if signature.is_null() {
        return PARAM_ERROR;
    }
    let signature = unsafe { std::slice::from_raw_parts(signature, signature_length) };
    let result =
        signing_of(key, padding, signed).and_then(|(how, bytes)| key_signing::verify(key, how, &bytes, signature));
    match result {
        Ok(()) => SUCCESS,
        Err(refusal) if refusal.status == VERIFY_FAILED => SSL_CRYPTO,
        Err(refusal) => refusal.status,
    }
}

extern "C" fn encrypt(
    key: Id,
    padding: u32,
    plain: *const u8,
    plain_length: usize,
    cipher: *mut u8,
    cipher_length: *mut usize,
) -> i32 {
    let (Some(key), Some(plain)) = (key_of(key), unsafe { borrowed(plain, plain_length) }) else {
        return PARAM_ERROR;
    };
    let Some(how) = sealing_of(padding) else {
        return PARAM_ERROR;
    };
    if cipher.is_null() || cipher_length.is_null() {
        return PARAM_ERROR;
    }
    match key_encryption::encrypt(key, how, plain) {
        Ok(made) => unsafe { hand_out(&made, cipher, cipher_length) },
        Err(refusal) => refusal.status,
    }
}

extern "C" fn decrypt(
    key: Id,
    padding: u32,
    cipher: *const u8,
    cipher_length: usize,
    plain: *mut u8,
    plain_length: *mut usize,
) -> i32 {
    let (Some(item), Some(cipher)) = (key_item_of(key), unsafe { borrowed(cipher, cipher_length) }) else {
        return PARAM_ERROR;
    };
    let key = match item.usable() {
        Ok(key) => key,
        Err(refusal) => return refusal.status,
    };
    let Some(how) = sealing_of(padding) else {
        return PARAM_ERROR;
    };
    if plain.is_null() || plain_length.is_null() {
        return PARAM_ERROR;
    }
    match key_encryption::decrypt(key, how, cipher) {
        // Without padding the old call gives the number without its leading zeros.
        Ok(made) if how == Sealing::RsaRaw => unsafe { hand_out(der::unsigned(&made), plain, plain_length) },
        Ok(made) => unsafe { hand_out(&made, plain, plain_length) },
        Err(refusal) => refusal.status,
    }
}

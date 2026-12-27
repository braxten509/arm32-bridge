//! Encrypting, decrypting and agreeing on a secret with `SecKey` keys.
//!
//! The calls are `SecKeyCreateEncryptedData`, `SecKeyCreateDecryptedData` and
//! `SecKeyCopyKeyExchangeResult`.
//!
//! Used by `super::register` and `super::key_legacy`. Uses `super::{key_algorithms, key_signing,
//! keys, elliptic_curve, rsa}`, `crate::apple_system::{key_engine, secret_bytes}` and
//! `crate::apple::core_data`. A private key is used only when its protection lets it.
//!
//! The formats are those Apple's `SecKey.h` describes: RSA with AES-GCM puts the wrapped AES key
//! first and proves the public key along; ECIES puts the sender's one-time public point first and
//! derives from it too. Both end in the 16 bytes of GCM's proof, and use 128-bit AES for curves up
//! to 256 bits and RSA keys below 4096, else 256-bit.
//!
//! Main parts, in order: sizes, `register`, RSA, ECIES, the derivation, the exchange, and the calls.

use crate::apple::core_data::crypto::Hash;
use crate::apple::core_data::{collections, data};
use crate::apple_objects::runtime::Id;
use crate::apple_system::key_engine::{self, Padding, TAG_BYTES};
use crate::apple_system::secret_bytes::SecretBytes;
use crate::loader::symbols::Registry;

use super::elliptic_curve::{PrivateKey as CurvePrivate, PublicKey as CurvePublic};
use super::key_algorithms::{algorithm_of, Algorithm, Refusal, Sealing};
use super::key_signing::data_bytes;
use super::keys::{key_item_of, key_of, Key};
use super::{fill_random, rsa, DECODE_ERROR};

const SHORT_KEY_BYTES: usize = 16;
const LONG_KEY_BYTES: usize = 32;
/// The largest curve that uses 128-bit AES.
const SHORT_CURVE_BITS: usize = 256;
/// The smallest RSA key that uses 256-bit AES.
const LONG_RSA_BITS: usize = 4096;
/// Bytes of the GCM nonce, both when fixed (all zero) and when derived.
const NONCE_BYTES: usize = 16;
/// The most a derivation hands out; far above any key.
const MOST_DERIVED_BYTES: i64 = 1 << 20;

const CANNOT_DECRYPT: Refusal = Refusal::parameter("The bytes could not be decrypted with this key.");

pub(super) fn register(registry: &mut Registry) {
    registry.function("SecKeyCreateEncryptedData", create_encrypted_data as usize);
    registry.function("SecKeyCreateDecryptedData", create_decrypted_data as usize);
    registry.function("SecKeyCopyKeyExchangeResult", copy_key_exchange_result as usize);
}

/// Encrypts with a public key.
pub(super) fn encrypt(key: &Key, how: Sealing, plain: &[u8]) -> Result<Vec<u8>, Refusal> {
    let failed = Refusal::parameter("The bytes could not be encrypted with this key.");
    match (key, how) {
        (Key::RsaPublic(public), Sealing::RsaRaw) => public.encrypt(Padding::None, plain).ok_or(failed),
        (Key::RsaPublic(public), Sealing::RsaPkcs1) => public.encrypt(Padding::Pkcs1, plain).ok_or(failed),
        (Key::RsaPublic(public), Sealing::RsaOaep(hash)) => public.encrypt(Padding::Oaep(hash), plain).ok_or(failed),
        (Key::RsaPublic(public), Sealing::RsaOaepGcm(hash)) => wrap_and_seal(public, hash, plain).ok_or(failed),
        (Key::EcPublic(public), Sealing::Curve { hash, derives_nonce }) => {
            seal_to_point(public, hash, derives_nonce, plain).ok_or(failed)
        }
        _ => Err(Refusal::unsupported()),
    }
}

/// Decrypts with a private key, or without AES with an RSA public key.
pub(super) fn decrypt(key: &Key, how: Sealing, cipher: &[u8]) -> Result<SecretBytes, Refusal> {
    let with_public = |public: &rsa::PublicKey, padding| {
        public
            .decrypt(padding, cipher)
            .map(SecretBytes::from_vector)
            .ok_or(CANNOT_DECRYPT)
    };
    match (key, how) {
        (Key::RsaPublic(public), Sealing::RsaRaw) => with_public(public, Padding::None),
        (Key::RsaPublic(public), Sealing::RsaPkcs1) => with_public(public, Padding::Pkcs1),
        (Key::RsaPublic(public), Sealing::RsaOaep(hash)) => with_public(public, Padding::Oaep(hash)),
        (Key::RsaPrivate(private), Sealing::RsaRaw) => private.decrypt(Padding::None, cipher).ok_or(CANNOT_DECRYPT),
        (Key::RsaPrivate(private), Sealing::RsaPkcs1) => private.decrypt(Padding::Pkcs1, cipher).ok_or(CANNOT_DECRYPT),
        (Key::RsaPrivate(private), Sealing::RsaOaep(hash)) => {
            private.decrypt(Padding::Oaep(hash), cipher).ok_or(CANNOT_DECRYPT)
        }
        (Key::RsaPrivate(private), Sealing::RsaOaepGcm(hash)) => {
            unwrap_and_open(private, hash, cipher).ok_or(CANNOT_DECRYPT)
        }
        (Key::EcPrivate(private), Sealing::Curve { hash, derives_nonce }) => {
            open_from_point(private, hash, derives_nonce, cipher).ok_or(CANNOT_DECRYPT)
        }
        _ => Err(Refusal::unsupported()),
    }
}

fn wrapped_key_bytes(modulus_bits: usize) -> usize {
    if modulus_bits >= LONG_RSA_BITS {
        LONG_KEY_BYTES
    } else {
        SHORT_KEY_BYTES
    }
}

fn wrap_and_seal(public: &rsa::PublicKey, hash: Hash, plain: &[u8]) -> Option<Vec<u8>> {
    let mut session = SecretBytes::zeroed(wrapped_key_bytes(public.bits()));
    if !fill_random(&mut session) {
        return None;
    }
    let mut out = public.encrypt(Padding::Oaep(hash), &session)?;
    out.extend(key_engine::seal(&session, &[0; NONCE_BYTES], &public.to_der(), plain)?);
    Some(out)
}

fn unwrap_and_open(private: &rsa::PrivateKey, hash: Hash, cipher: &[u8]) -> Option<SecretBytes> {
    let size = private.public.block_size();
    if cipher.len() < size + TAG_BYTES {
        return None;
    }
    let (wrapped, sealed) = cipher.split_at(size);
    let session = private.decrypt(Padding::Oaep(hash), wrapped)?;
    if session.len() != wrapped_key_bytes(private.public.bits()) {
        return None;
    }
    key_engine::open(&session, &[0; NONCE_BYTES], &private.public.to_der(), sealed)
}

/// The AES key and nonce ECIES derives from the agreed secret and the sender's point.
fn curve_keys(
    secret: &[u8],
    point: &[u8],
    curve_bits: usize,
    hash: Hash,
    derives_nonce: bool,
) -> (SecretBytes, [u8; NONCE_BYTES]) {
    let key_bytes = if curve_bits <= SHORT_CURVE_BITS {
        SHORT_KEY_BYTES
    } else {
        LONG_KEY_BYTES
    };
    let extra = if derives_nonce { NONCE_BYTES } else { 0 };
    let mut material = derive(hash, secret, point, key_bytes + extra);
    let mut nonce = [0u8; NONCE_BYTES];
    if derives_nonce {
        nonce.copy_from_slice(&material[key_bytes..]);
    }
    material.truncate(key_bytes);
    (material, nonce)
}

fn seal_to_point(public: &CurvePublic, hash: Hash, derives_nonce: bool, plain: &[u8]) -> Option<Vec<u8>> {
    let once = CurvePrivate::generate(public.curve)?;
    let secret = once.shared_secret(public)?;
    let point = &once.public.encoded;
    let (key, nonce) = curve_keys(&secret, point, public.curve.bits(), hash, derives_nonce);
    let mut out = point.clone();
    out.extend(key_engine::seal(&key, &nonce, &[], plain)?);
    Some(out)
}

fn open_from_point(private: &CurvePrivate, hash: Hash, derives_nonce: bool, cipher: &[u8]) -> Option<SecretBytes> {
    let curve = private.public.curve;
    let point_bytes = 1 + 2 * curve.field_bytes();
    if cipher.len() < point_bytes + TAG_BYTES {
        return None;
    }
    let (point, sealed) = cipher.split_at(point_bytes);
    let secret = private.shared_secret(&CurvePublic::on(curve, point)?)?;
    let (key, nonce) = curve_keys(&secret, point, curve.bits(), hash, derives_nonce);
    key_engine::open(&key, &nonce, &[], sealed)
}

/// The key derivation of ANSI X9.63: hashes of the secret, a counter and the shared bytes, in a row.
fn derive(hash: Hash, secret: &[u8], shared_info: &[u8], length: usize) -> SecretBytes {
    let mut out = SecretBytes::zeroed(length);
    for (counter, chunk) in out.chunks_mut(hash.length()).enumerate() {
        let number = (counter as u32 + 1).to_be_bytes();
        let input = SecretBytes::concat(&[secret, &number, shared_info]);
        let digest = SecretBytes::from_vector(hash.digest(&input));
        chunk.copy_from_slice(&digest[..chunk.len()]);
    }
    out
}

fn exchange(private: &Key, hash: Option<Hash>, public: &Key, parameters: Id) -> Result<SecretBytes, Refusal> {
    let (Key::EcPrivate(private), Key::EcPublic(public)) = (private, public) else {
        return Err(Refusal::unsupported());
    };
    if private.public.curve.bits() != public.curve.bits() {
        return Err(Refusal {
            status: DECODE_ERROR,
            reason: "The two keys are not on the same curve.",
        });
    }
    let secret = private
        .shared_secret(public)
        .ok_or(Refusal::parameter("The keys could not agree on a secret."))?;
    let Some(hash) = hash else {
        return Ok(secret);
    };
    if parameters == 0 || !collections::is_dictionary(parameters) {
        return Err(Refusal::parameter("The requested size is missing."));
    }
    let size = collections::dictionary_named(parameters, "requestedSize");
    if size == 0 || !collections::is_number(size) {
        return Err(Refusal::parameter("The requested size is missing."));
    }
    let size = collections::number_as_i64(size);
    if !(1..=MOST_DERIVED_BYTES).contains(&size) {
        return Err(Refusal::parameter("The requested size is out of range."));
    }
    let shared = collections::dictionary_named(parameters, "sharedInfo");
    let shared = if shared == 0 { Vec::new() } else { data_bytes(shared)? };
    Ok(derive(hash, &secret, &shared, size as usize))
}

fn hand_back(result: Result<SecretBytes, Refusal>, error_out: *mut Id) -> Id {
    match result {
        Ok(bytes) => data::make(&bytes),
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

extern "C" fn create_encrypted_data(key: Id, algorithm: Id, plain: Id, error_out: *mut Id) -> Id {
    let result = match (key_of(key), algorithm_of(algorithm)) {
        (Some(key), Some(Algorithm::Sealing(how))) => {
            data_bytes(plain).and_then(|plain| encrypt(key, how, &SecretBytes::from_vector(plain)))
        }
        _ => Err(Refusal::unsupported()),
    };
    hand_back(result.map(SecretBytes::from_vector), error_out)
}

extern "C" fn create_decrypted_data(key: Id, algorithm: Id, cipher: Id, error_out: *mut Id) -> Id {
    let result = match (key_item_of(key), algorithm_of(algorithm)) {
        (Some(item), Some(Algorithm::Sealing(how))) => item
            .usable()
            .and_then(|key| data_bytes(cipher).and_then(|cipher| decrypt(key, how, &cipher))),
        _ => Err(Refusal::unsupported()),
    };
    hand_back(result, error_out)
}

extern "C" fn copy_key_exchange_result(
    private_key: Id,
    algorithm: Id,
    public_key: Id,
    parameters: Id,
    error_out: *mut Id,
) -> Id {
    let result = match (key_item_of(private_key), algorithm_of(algorithm), key_of(public_key)) {
        (Some(item), Some(Algorithm::Exchange(hash)), Some(public)) => item
            .usable()
            .and_then(|private| exchange(private, hash, public, parameters)),
        _ => Err(Refusal::unsupported()),
    };
    hand_back(result, error_out)
}

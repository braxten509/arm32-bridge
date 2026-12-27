//! The key work on Android, sent to `IosSecKeys.kt` through the activity.
//!
//! Used by `super`. Uses `crate::apple_system::{java_bytes, secret_bytes}` and
//! `crate::apple::core_data::crypto::Hash`.
//!
//! A request is the operation's number and then each part behind its four-byte length. An answer is
//! one byte saying whether it worked, then the result.
//!
//! Main parts, in order: operation numbers, RSA, elliptic curves, AES-GCM, new keys, HMAC, and the call.

use super::Padding;
use crate::apple::core_data::crypto::Hash;
use crate::apple_system::java_bytes::call_activity_with_secret_bytes;
use crate::apple_system::secret_bytes::SecretBytes;

const RSA_PUBLIC: u8 = 1;
const RSA_PRIVATE: u8 = 2;
const CURVE_SIGN: u8 = 3;
const CURVE_VERIFY: u8 = 4;
const SHARED_SECRET: u8 = 5;
const SEAL: u8 = 6;
const OPEN: u8 = 7;
const GENERATE_RSA: u8 = 8;
const GENERATE_CURVE: u8 = 9;
const HMAC_SHA256: u8 = 10;

/// The activity does the work, so the phone always has it.
pub(crate) fn is_available() -> bool {
    true
}

/// Android's own v1.5 decryption throws on a wrong block, so it is never used (see `IosSecKeys.kt`).
pub(crate) fn has_implicit_rejection() -> bool {
    false
}

pub(crate) fn rsa_public(public_key: &[u8], padding: Padding, input: &[u8]) -> Option<Vec<u8>> {
    let (name, hash) = padding_names(padding);
    call(RSA_PUBLIC, &[name, hash, public_key, input]).map(|answer| answer.to_vec())
}

pub(crate) fn rsa_private(private_key: &[u8], padding: Padding, input: &[u8]) -> Option<SecretBytes> {
    let (name, hash) = padding_names(padding);
    call(RSA_PRIVATE, &[name, hash, private_key, input])
}

pub(crate) fn curve_sign(private_key: &[u8], digest: &[u8]) -> Option<Vec<u8>> {
    call(CURVE_SIGN, &[private_key, digest]).map(|answer| answer.to_vec())
}

pub(crate) fn curve_verify(public_key: &[u8], digest: &[u8], signature: &[u8]) -> bool {
    call(CURVE_VERIFY, &[public_key, digest, signature]).is_some_and(|answer| *answer == [1])
}

pub(crate) fn shared_secret(private_key: &[u8], other_public_key: &[u8]) -> Option<SecretBytes> {
    call(SHARED_SECRET, &[private_key, other_public_key])
}

/// Encrypts with AES-GCM; the proof follows the encrypted bytes.
pub(crate) fn seal(key: &[u8], nonce: &[u8], associated: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    call(SEAL, &[key, nonce, associated, plain]).map(|answer| answer.to_vec())
}

/// Decrypts AES-GCM; `None` when the proof does not fit.
pub(crate) fn open(key: &[u8], nonce: &[u8], associated: &[u8], sealed: &[u8]) -> Option<SecretBytes> {
    call(OPEN, &[key, nonce, associated, sealed])
}

pub(crate) fn generate_rsa(bits: usize) -> Option<SecretBytes> {
    call(GENERATE_RSA, &[&(bits as u32).to_be_bytes()])
}

pub(crate) fn generate_curve(bits: usize) -> Option<SecretBytes> {
    let name: &[u8] = match bits {
        256 => b"secp256r1",
        384 => b"secp384r1",
        521 => b"secp521r1",
        _ => return None,
    };
    call(GENERATE_CURVE, &[name])
}

pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> Option<SecretBytes> {
    call(HMAC_SHA256, &[key, data])
}

/// The padding's name and its hash's name, as `IosSecKeys.kt` reads them.
fn padding_names(padding: Padding) -> (&'static [u8], &'static [u8]) {
    match padding {
        Padding::None => (b"none", b""),
        Padding::Pkcs1 => (b"pkcs1", b""),
        Padding::Oaep(hash) => (
            b"oaep",
            match hash {
                Hash::Sha1 => b"SHA-1",
                Hash::Sha224 => b"SHA-224",
                Hash::Sha256 => b"SHA-256",
                Hash::Sha384 => b"SHA-384",
                Hash::Sha512 => b"SHA-512",
            },
        ),
    }
}

fn call(operation: u8, parts: &[&[u8]]) -> Option<SecretBytes> {
    let lengths = parts
        .iter()
        .map(|part| u32::try_from(part.len()).map(u32::to_be_bytes))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let number = [operation];
    let mut pieces: Vec<&[u8]> = vec![&number];
    for (length, part) in lengths.iter().zip(parts) {
        pieces.extend([&length[..], part]);
    }
    let answer = call_activity_with_secret_bytes(c"keyCall", &SecretBytes::concat(&pieces)).ok()?;
    let (&worked, body) = answer.split_first()?;
    (worked == 1).then(|| SecretBytes::copy_of(body))
}

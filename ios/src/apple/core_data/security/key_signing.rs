//! Signing and verifying with RSA and ECDSA keys (`SecKeyCreateSignature`, `SecKeyVerifySignature`).
//!
//! Used by `super::register` and `super::key_legacy`. Uses `super::{der, key_algorithms, keys, rsa,
//! rsa_padding}` and `crate::apple::core_data::{crypto, data}`.
//!
//! A private key signs only when its protection lets it (`keys::KeyItem::usable`): never silently.
//!
//! Main parts, in order: `register`, `sign`, `verify`, the bytes that are signed, and the two calls.

use crate::apple::core_data::crypto::Hash;
use crate::apple::core_data::data;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::key_algorithms::{algorithm_of, Algorithm, Refusal, Signing};
use super::keys::{key_item_of, key_of, Key};
use super::{der, fill_random, rsa, rsa_padding};

pub(super) fn register(registry: &mut Registry) {
    registry.function("SecKeyCreateSignature", create_signature as usize);
    registry.function("SecKeyVerifySignature", verify_signature as usize);
}

/// Signs `input` with a private key.
pub(super) fn sign(key: &Key, how: Signing, input: &[u8]) -> Result<Vec<u8>, Refusal> {
    let failed = Refusal::parameter("The key could not sign these bytes.");
    match (key, how) {
        (Key::EcPrivate(private), Signing::Curve { joined, hash, message }) => {
            let digest = digest_of(input, hash, message)?;
            let signature = if joined {
                private.sign_raw(&digest)
            } else {
                private.sign(&digest)
            };
            signature.ok_or(failed)
        }
        (Key::RsaPrivate(private), how) => {
            let block = rsa_block(&private.public, how, input)?;
            Ok(private.raw(&block).ok_or(failed)?.to_vec())
        }
        _ => Err(Refusal::unsupported()),
    }
}

/// Checks `signature` over `input`. An RSA private key checks with its public half.
pub(super) fn verify(key: &Key, how: Signing, input: &[u8], signature: &[u8]) -> Result<(), Refusal> {
    let good = match (key, how) {
        (Key::EcPublic(public), Signing::Curve { joined, hash, message }) => {
            let digest = digest_of(input, hash, message)?;
            if joined {
                public.verify_raw(&digest, signature)
            } else {
                public.verify(&digest, signature)
            }
        }
        (Key::RsaPublic(_) | Key::RsaPrivate(_), how) => {
            let public = match key {
                Key::RsaPrivate(private) => &private.public,
                Key::RsaPublic(public) => public,
                _ => return Err(Refusal::unsupported()),
            };
            let opened = (signature.len() == public.block_size())
                .then(|| public.raw(signature))
                .flatten();
            match how {
                Signing::RsaPss { hash, message } => {
                    let digest = digest_of(input, Some(hash), message)?;
                    opened.is_some_and(|block| {
                        rsa_padding::pss_matches(hash, &digest, &block, public.bits(), hash.length())
                    })
                }
                // Apple compares what the signature opens to as a number, without leading zeros, with
                // the bytes given, so bytes that start with a zero never verify.
                Signing::RsaRaw => opened.is_some_and(|block| der::unsigned(&block) == input),
                how => {
                    let expected = rsa_block(public, how, input)?;
                    opened.is_some_and(|block| block == expected)
                }
            }
        }
        _ => return Err(Refusal::unsupported()),
    };
    good.then_some(()).ok_or(Refusal::not_verified())
}

/// The block the bare RSA operation works on, as long as the modulus.
fn rsa_block(public: &rsa::PublicKey, how: Signing, input: &[u8]) -> Result<Vec<u8>, Refusal> {
    let size = public.block_size();
    let too_long = Refusal::parameter("The bytes to sign are too long for the key.");
    match how {
        Signing::RsaRaw => {
            let mut block = vec![0u8; size.checked_sub(input.len()).ok_or(too_long)?];
            block.extend_from_slice(input);
            Ok(block)
        }
        Signing::RsaPkcs1 { hash, message } => {
            // Apple signs a v1.5 digest form's bytes whatever their number, unlike ECDSA and PSS.
            let content = match hash {
                Some(hash) if message => rsa_padding::digest_info(hash, &hash.digest(input)),
                Some(hash) => rsa_padding::digest_info(hash, input),
                None => input.to_vec(),
            };
            rsa_padding::signature_block(&content, size).ok_or(too_long)
        }
        Signing::RsaPss { hash, message } => {
            let digest = digest_of(input, Some(hash), message)?;
            rsa_padding::pss_block(hash, &digest, public.bits(), fill_random)
                .ok_or(Refusal::parameter("The key is too short for this hash."))
        }
        Signing::Curve { .. } => Err(Refusal::unsupported()),
    }
}

/// The digest to sign: made here from a message, or the caller's, which must have the hash's length.
fn digest_of(input: &[u8], hash: Option<Hash>, message: bool) -> Result<Vec<u8>, Refusal> {
    match hash {
        Some(hash) if message => Ok(hash.digest(input)),
        Some(hash) if input.len() != hash.length() => Err(Refusal::parameter(
            "The digest does not have the length of the algorithm's hash.",
        )),
        _ => Ok(input.to_vec()),
    }
}

/// The bytes of a `CFData` the caller handed over.
pub(super) fn data_bytes(object: Id) -> Result<Vec<u8>, Refusal> {
    if object == 0 || !data::is_data(object) {
        return Err(Refusal::parameter("Data was expected."));
    }
    Ok(data::bytes(object))
}

extern "C" fn create_signature(key: Id, algorithm: Id, data_to_sign: Id, error_out: *mut Id) -> Id {
    let result = match (key_item_of(key), algorithm_of(algorithm)) {
        (Some(item), Some(Algorithm::Signing(how))) => item
            .usable()
            .and_then(|key| data_bytes(data_to_sign).and_then(|input| sign(key, how, &input))),
        _ => Err(Refusal::unsupported()),
    };
    match result {
        Ok(signature) => data::make(&signature),
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

extern "C" fn verify_signature(key: Id, algorithm: Id, signed_data: Id, signature: Id, error_out: *mut Id) -> u8 {
    let result = match (key_of(key), algorithm_of(algorithm)) {
        (Some(key), Some(Algorithm::Signing(how))) => {
            data_bytes(signed_data).and_then(|input| verify(key, how, &input, &data_bytes(signature)?))
        }
        _ => Err(Refusal::unsupported()),
    };
    match result {
        Ok(()) => 1,
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

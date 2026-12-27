//! Apple's `SecKeyAlgorithm` names, what each key can do with them, and why a key call says no.
//!
//! Used by `super::{key_signing, key_encryption, key_legacy, key_management}`.
//! Uses `super::keys`, `crate::apple::core_data::{crypto, string}`, `crate::apple_system::key_engine` and
//! `loader::symbols`.
//!
//! Main parts, in order: `Algorithm` and its kinds, `Refusal`, reading a name, the support table,
//! and `SecKeyIsAlgorithmSupported`.

use crate::apple::core_data::crypto::Hash;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::apple_system::key_engine;
use crate::loader::symbols::{leak, Registry};

use super::keys::{key_of, Key};
use super::{set_cf_error, PARAM_ERROR, VERIFY_FAILED};

/// The one algorithm name that is not in the shared constants table.
const PSS_SHA256_MESSAGE: &str = "algid:sign:RSA:message-PSS:SHA256:SHA256:32";

/// The values of `SecKeyOperationType`.
const SIGN: isize = 0;
const VERIFY: isize = 1;
const ENCRYPT: isize = 2;
const DECRYPT: isize = 3;
const EXCHANGE: isize = 4;

/// How a signature is made. `hash` is the hash named; `message` says the caller gives the whole message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Signing {
    /// The bare private operation.
    RsaRaw,
    /// PKCS#1 v1.5; without a hash the caller's bytes are signed as they are.
    RsaPkcs1 { hash: Option<Hash>, message: bool },
    /// PSS with a salt and mask of the same hash.
    RsaPss { hash: Hash, message: bool },
    /// ECDSA; `joined` is RFC 4754's `r || s` instead of X9.62's DER.
    Curve {
        joined: bool,
        hash: Option<Hash>,
        message: bool,
    },
}

/// How bytes are encrypted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sealing {
    RsaRaw,
    RsaPkcs1,
    RsaOaep(Hash),
    /// A fresh AES key wrapped with OAEP, then AES-GCM.
    RsaOaepGcm(Hash),
    /// ECIES with the X9.63 derivation and AES-GCM. On these curves the cofactor is one, so the two
    /// kinds of agreement give the same bytes.
    Curve {
        hash: Hash,
        derives_nonce: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Algorithm {
    Signing(Signing),
    Sealing(Sealing),
    /// ECDH, with the X9.63 derivation when it names a hash.
    Exchange(Option<Hash>),
}

/// Why a key call gives nothing: an `OSStatus` and a sentence for the `CFError`.
pub(super) struct Refusal {
    pub status: i32,
    pub reason: &'static str,
}

impl Refusal {
    pub(super) const fn parameter(reason: &'static str) -> Refusal {
        Refusal {
            status: PARAM_ERROR,
            reason,
        }
    }

    pub(super) const fn unsupported() -> Refusal {
        Refusal::parameter("The key does not support this operation and algorithm.")
    }

    pub(super) const fn not_verified() -> Refusal {
        Refusal {
            status: VERIFY_FAILED,
            reason: "The signature does not verify.",
        }
    }

    /// Writes the error where the caller asked for it.
    pub(super) fn report(&self, error_out: *mut Id) {
        set_cf_error(error_out, self.status, self.reason);
    }
}

impl Algorithm {
    /// Reads an algorithm's name, the value of one of the `kSecKeyAlgorithm…` constants.
    pub(super) fn named(name: &str) -> Option<Algorithm> {
        let parts: Vec<&str> = name.strip_prefix("algid:")?.split(':').collect();
        let algorithm = match parts.as_slice() {
            ["sign", "RSA", rest @ ..] => Algorithm::Signing(rsa_signing(rest)?),
            ["sign", "ECDSA", "RFC4754"] => Algorithm::Signing(Signing::Curve {
                joined: true,
                hash: None,
                message: false,
            }),
            ["sign", "ECDSA", form, rest @ ..] => {
                let (kind, shape) = form.split_once('-')?;
                let message = match kind {
                    "digest" => false,
                    "message" => true,
                    _ => return None,
                };
                let joined = match shape {
                    "X962" => false,
                    "RFC4754" => true,
                    _ => return None,
                };
                let hash = match rest {
                    [] if !message => None,
                    [hash] => Some(hash_named(hash)?),
                    _ => return None,
                };
                Algorithm::Signing(Signing::Curve { joined, hash, message })
            }
            ["encrypt", "RSA", "raw"] => Algorithm::Sealing(Sealing::RsaRaw),
            ["encrypt", "RSA", "PKCS1"] => Algorithm::Sealing(Sealing::RsaPkcs1),
            ["encrypt", "RSA", "OAEP", hash] => Algorithm::Sealing(Sealing::RsaOaep(hash_named(hash)?)),
            ["encrypt", "RSA", "OAEP", hash, "AESGCM"] => Algorithm::Sealing(Sealing::RsaOaepGcm(hash_named(hash)?)),
            ["encrypt", "ECIES", "ECDH" | "ECDHC", "KDFX963", hash, mode] => {
                let derives_nonce = match *mode {
                    "AESGCM" => false,
                    "AESGCM-KDFIV" => true,
                    _ => return None,
                };
                Algorithm::Sealing(Sealing::Curve {
                    hash: hash_named(hash)?,
                    derives_nonce,
                })
            }
            ["keyexchange", "ECDH" | "ECDHC"] => Algorithm::Exchange(None),
            ["keyexchange", "ECDH" | "ECDHC", "KDFX963", hash] => Algorithm::Exchange(Some(hash_named(hash)?)),
            _ => return None,
        };
        Some(algorithm)
    }

    /// Whether `key` can do `operation` (a `SecKeyOperationType`) with this algorithm.
    fn suits(self, key: &Key, operation: isize) -> bool {
        let private = key.is_private();
        let rsa = key.is_rsa();
        match self {
            // An RSA private key also verifies; a curve's halves each do one thing.
            Algorithm::Signing(how) => {
                let right_half = (operation == SIGN && private) || (operation == VERIFY && (rsa || !private));
                right_half && rsa != matches!(how, Signing::Curve { .. })
            }
            // An RSA public key also "decrypts", except the form with AES.
            Algorithm::Sealing(how) => {
                let public_opens = rsa && !matches!(how, Sealing::RsaOaepGcm(_));
                let right_half =
                    (operation == ENCRYPT && !private) || (operation == DECRYPT && (private || public_opens));
                right_half && rsa != matches!(how, Sealing::Curve { .. })
            }
            Algorithm::Exchange(_) => operation == EXCHANGE && private && !rsa,
        }
    }
}

/// The algorithm a `CFString` names.
pub(super) fn algorithm_of(name: Id) -> Option<Algorithm> {
    if name == 0 || !string::is_string(name) {
        return None;
    }
    Algorithm::named(&string::get(name))
}

pub(super) fn register(registry: &mut Registry) {
    registry.data(
        "kSecKeyAlgorithmRSASignatureMessagePSSSHA256",
        leak(string::make(PSS_SHA256_MESSAGE)),
    );
    registry.function("SecKeyIsAlgorithmSupported", is_algorithm_supported as usize);
}

fn rsa_signing(parts: &[&str]) -> Option<Signing> {
    let how = match parts {
        ["raw"] => Signing::RsaRaw,
        ["digest-PKCS1v15"] => Signing::RsaPkcs1 {
            hash: None,
            message: false,
        },
        ["digest-PKCS1v15", hash] => Signing::RsaPkcs1 {
            hash: Some(hash_named(hash)?),
            message: false,
        },
        ["message-PKCS1v15", hash] => Signing::RsaPkcs1 {
            hash: Some(hash_named(hash)?),
            message: true,
        },
        [form @ ("digest-PSS" | "message-PSS"), hash, mask_hash, salt] => {
            let hash_kind = hash_named(hash)?;
            // The SDK's SHA-224 names end in 24, not in the digest's 28 bytes. The salt used is
            // the digest's length for every hash, this one too.
            let named_salt = match hash_kind {
                Hash::Sha224 => 24,
                _ => hash_kind.length(),
            };
            if hash != mask_hash || salt.parse() != Ok(named_salt) {
                return None;
            }
            Signing::RsaPss {
                hash: hash_kind,
                message: *form == "message-PSS",
            }
        }
        _ => return None,
    };
    Some(how)
}

fn hash_named(name: &str) -> Option<Hash> {
    match name {
        "SHA1" => Some(Hash::Sha1),
        "SHA224" => Some(Hash::Sha224),
        "SHA256" => Some(Hash::Sha256),
        "SHA384" => Some(Hash::Sha384),
        "SHA512" => Some(Hash::Sha512),
        _ => None,
    }
}

/// Whether the key can do this, and there is a library here to do it with.
extern "C" fn is_algorithm_supported(key: Id, operation: isize, algorithm: Id) -> u8 {
    let answer = key_of(key)
        .zip(algorithm_of(algorithm))
        .is_some_and(|(key, algorithm)| algorithm.suits(key, operation));
    u8::from(answer && key_engine::is_available())
}

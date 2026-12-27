//! RSA and elliptic-curve key work and AES-GCM, done by the system's own cryptography.
//!
//! Used by `crate::apple::core_data::security` for Apple's `SecKey` calls and certificate keys.
//! Uses `openssl` (Linux PC: `libcrypto.so.3`) or `java` (Android: `java.security` and `javax.crypto`).
//! Public keys come in as `SubjectPublicKeyInfo` and private keys as PKCS#8 or their curve or RSA form.
//! Nothing here does arithmetic of its own, and random numbers come from the system.
//!
//! Whatever is secret comes back as `super::secret_bytes::SecretBytes`, which wipes itself.
//!
//! Main parts, in order: the backend for this system, then `Padding` and the shared sizes.

use crate::apple::core_data::crypto::Hash;

#[cfg(target_os = "android")]
mod java;
#[cfg(target_os = "android")]
pub(crate) use java::{
    curve_sign, curve_verify, generate_curve, generate_rsa, has_implicit_rejection, hmac_sha256, is_available, open,
    rsa_private, rsa_public, seal, shared_secret,
};
#[cfg(not(target_os = "android"))]
mod openssl;
#[cfg(not(target_os = "android"))]
pub(crate) use openssl::{
    curve_sign, curve_verify, generate_curve, generate_rsa, has_implicit_rejection, hmac_sha256, is_available, open,
    rsa_private, rsa_public, seal, shared_secret,
};

/// How a block is wrapped before RSA works on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Padding {
    /// The bare operation on a number as long as the key.
    None,
    /// PKCS#1 v1.5 for encryption.
    Pkcs1,
    /// OAEP with this hash, also inside its mask.
    Oaep(Hash),
}

/// Bytes of the proof AES-GCM adds after what it encrypts.
pub(crate) const TAG_BYTES: usize = 16;

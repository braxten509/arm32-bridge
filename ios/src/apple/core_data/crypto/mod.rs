//! CommonCrypto hashing, encryption, and password-key entry points.
//!
//! Covers the MD5 and SHA digests, `CCHmac` (one-shot and in pieces), `CCCrypt`, the `CCCryptor`
//! functions, `CCKeyDerivationPBKDF`, and `CCRandomGenerateBytes`.
//!
//! Used by `crate::apple::register`, `crate::apple::core_data::security_key` tests, and
//! `crate::iphone_32bit` (via `md5`, `sha1`, `sha256`, `crypt`, `Cryptor`, and `cc_crypt`).
//!
//! Uses `crate::loader::symbols::Registry` and delegates hashing to `digest` and `wide_digest`,
//! ciphers to `cipher` (via `cipher_calls`), streaming HMAC to `streaming_hmac`, PBKDF2 to
//! `derivation`, hash dispatch to `hash_kind`, `CCRandomGenerateBytes` to `random_bytes`, and what
//! our CryptoKit needs to `keys`.
//!
//! Main parts, in order: submodule declarations, public re-exports, `register`, and shared raw
//! byte-slice helpers used by both submodules.

pub mod cipher;
mod cipher_calls;
pub mod derivation;
pub mod digest;
pub mod hash_kind;
mod keys;
pub mod legacy_digests;
mod random_bytes;
mod streaming_hmac;
mod wide_digest;
mod wide_streams;

#[cfg(feature = "own_tests")]
mod crypto_tests;

use crate::loader::symbols::Registry;

pub use cipher::cc_crypt;
pub use cipher::{crypt, Cryptor};
pub use derivation::pbkdf2;
pub use digest::{md5, sha1, sha256, RunningSha256};
pub use hash_kind::Hash;

/// Registers CommonCrypto digest, HMAC, encryption, and key derivation C entry points.
pub fn register(registry: &mut Registry) {
    digest::register(registry);
    legacy_digests::register(registry);
    cipher_calls::register(registry);
    derivation::register(registry);
    random_bytes::register(registry);
    streaming_hmac::register(registry);
    wide_streams::register(registry);
    keys::register(registry);
}

/// Views a raw pointer and length as an immutable byte slice, returning `&[]` if null or empty.
pub(super) unsafe fn read_bytes<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if data.is_null() || length == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data, length)
    }
}

/// Copies `source` into `out` when `out` is non-null, returning `out`.
pub(super) unsafe fn write_bytes(out: *mut u8, source: &[u8]) -> *mut u8 {
    if !out.is_null() {
        std::ptr::copy_nonoverlapping(source.as_ptr(), out, source.len());
    }
    out
}

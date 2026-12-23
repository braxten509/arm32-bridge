//! CommonCrypto hashing, encryption, and password-key entry points.
//!
//! Covers `CC_MD5`, `CC_SHA1`, `CC_SHA256`, `CCHmac`, `CCCrypt`, and `CCKeyDerivationPBKDF`.
//!
//! Used by `crate::apple::register`, `crate::apple::core_data::security_key` tests, and
//! `crate::iphone_32bit` (via `md5`, `sha1`, `sha256`, `crypt`, `Cryptor`, and `cc_crypt`).
//!
//! Uses `crate::loader::symbols::Registry` and delegates hashing to `digest` and `wide_digest`,
//! block/stream ciphers to `cipher`, and PBKDF2 to `derivation`.
//!
//! Main parts, in order: submodule declarations, public re-exports, `register`, and shared raw
//! byte-slice helpers used by both submodules.

mod cipher;
mod derivation;
mod digest;
mod wide_digest;

#[cfg(test)]
mod crypto_tests;

use crate::loader::symbols::Registry;

pub(crate) use cipher::cc_crypt;
pub use cipher::{crypt, Cryptor};
pub use digest::{md5, sha1, sha256};

/// Registers CommonCrypto digest, HMAC, one-shot encryption, and key derivation C entry points.
pub fn register(registry: &mut Registry) {
    digest::register(registry);
    cipher::register(registry);
    derivation::register(registry);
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

//! The SHA hash kinds by name, for code that picks one at run time.
//!
//! Used by `super` (which re-exports `Hash`), `super::derivation`, and
//! `crate::apple::core_data::security` (signatures, certificates and PKCS#12).
//! Uses `super::{digest, wide_digest}`.
//!
//! Main parts, in order: the `Hash` enum, its digest, sizes, and HMAC.

use super::digest::{hmac_with_block, sha1, sha224, sha256};
use super::wide_digest::{sha384, sha512};

/// Bytes one round of SHA-1, SHA-224 and SHA-256 reads.
const NARROW_BLOCK_BYTES: usize = 64;
/// Bytes one round of SHA-384 and SHA-512 reads.
const WIDE_BLOCK_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub(crate) fn digest(self, data: &[u8]) -> Vec<u8> {
        self.function()(data)
    }

    /// Bytes in the digest.
    pub(crate) fn length(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha224 => 28,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    /// Bytes one round of the hash reads.
    pub(crate) fn block_bytes(self) -> usize {
        match self {
            Hash::Sha1 | Hash::Sha224 | Hash::Sha256 => NARROW_BLOCK_BYTES,
            Hash::Sha384 | Hash::Sha512 => WIDE_BLOCK_BYTES,
        }
    }

    pub(crate) fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        hmac_with_block(self.function(), self.block_bytes(), key, data)
    }

    fn function(self) -> fn(&[u8]) -> Vec<u8> {
        match self {
            Hash::Sha1 => |data| sha1(data).to_vec(),
            Hash::Sha224 => |data| sha224(data).to_vec(),
            Hash::Sha256 => |data| sha256(data).to_vec(),
            Hash::Sha384 => sha384,
            Hash::Sha512 => sha512,
        }
    }
}

//! `CCKeyDerivationPBKDF`: PBKDF2 (RFC 8018) keys from a password, as CommonCrypto makes them.
//!
//! Registered by `super::register`. Uses the hashes and HMAC of `super::digest` and
//! `super::wide_digest`, `super::hash_kind`, CommonCrypto's status numbers from `super::cipher`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: Apple's algorithm numbers, `register`, the C entry point, and
//! the PBKDF2 loop, also used by Security's PKCS#12 import through `pbkdf2`.

use super::cipher::{PARAM_ERROR, SUCCESS};
use super::digest::{hmac_with_block, sha1, sha224, sha256};
use super::hash_kind::Hash;
use super::read_bytes;
use super::wide_digest::{sha384, sha512, WIDE_BLOCK_BYTES};
use crate::loader::symbols::Registry;

/// `kCCPBKDF2`, the only `CCPBKDFAlgorithm`.
const ALGORITHM_PBKDF2: u32 = 2;
/// `CCPseudoRandomAlgorithm` numbers: HMAC over each hash.
const HMAC_SHA1: u32 = 1;
const HMAC_SHA224: u32 = 2;
const HMAC_SHA256: u32 = 3;
const HMAC_SHA384: u32 = 4;
const HMAC_SHA512: u32 = 5;
const NARROW_BLOCK_BYTES: usize = 64;

pub(super) fn register(registry: &mut Registry) {
    registry.function("CCKeyDerivationPBKDF", key_derivation as usize);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn key_derivation(
    algorithm: u32,
    password: *const u8,
    password_length: usize,
    salt: *const u8,
    salt_length: usize,
    pseudo_random: u32,
    rounds: u32,
    derived_key: *mut u8,
    derived_key_length: usize,
) -> i32 {
    let (hash, block_bytes): (fn(&[u8]) -> Vec<u8>, usize) = match pseudo_random {
        HMAC_SHA1 => (|data| sha1(data).to_vec(), NARROW_BLOCK_BYTES),
        HMAC_SHA224 => (|data| sha224(data).to_vec(), NARROW_BLOCK_BYTES),
        HMAC_SHA256 => (|data| sha256(data).to_vec(), NARROW_BLOCK_BYTES),
        HMAC_SHA384 => (sha384, WIDE_BLOCK_BYTES),
        HMAC_SHA512 => (sha512, WIDE_BLOCK_BYTES),
        _ => return PARAM_ERROR,
    };
    if algorithm != ALGORITHM_PBKDF2
        || password.is_null()
        || (salt.is_null() && salt_length != 0)
        || rounds == 0
        || derived_key.is_null()
        || derived_key_length == 0
    {
        return PARAM_ERROR;
    }
    // Both inputs are copied first: the key may be written over either.
    let mut key = unsafe { read_bytes(password, password_length) }.to_vec();
    let mut first_message = unsafe { read_bytes(salt, salt_length) }.to_vec();
    // HMAC hashes a long key before use; doing it once here gives the same result.
    if key.len() > block_bytes {
        key = hash(&key);
    }
    // Zeroed first: a caller's fresh buffer holds nothing a slice may be made over.
    let out = unsafe {
        std::ptr::write_bytes(derived_key, 0, derived_key_length);
        std::slice::from_raw_parts_mut(derived_key, derived_key_length)
    };
    let keyed = |data: &[u8]| hmac_with_block(hash, block_bytes, &key, data);
    fill_blocks(out, &mut first_message, rounds, keyed);
    SUCCESS
}

/// PBKDF2 with HMAC over `hash`, filling all of `out`.
pub(crate) fn pbkdf2(hash: Hash, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) {
    let mut salt = salt.to_vec();
    fill_blocks(out, &mut salt, rounds, |data| hash.hmac(password, data));
}

/// PBKDF2's blocks: each is the XOR of `rounds` chained HMACs, the first one
/// over the salt and the block's number.
fn fill_blocks(out: &mut [u8], salt: &mut Vec<u8>, rounds: u32, keyed: impl Fn(&[u8]) -> Vec<u8>) {
    let salt_length = salt.len();
    let digest_bytes = keyed(&[]).len();
    for (index, chunk) in out.chunks_mut(digest_bytes).enumerate() {
        salt.truncate(salt_length);
        salt.extend_from_slice(&(index as u32).wrapping_add(1).to_be_bytes());
        let mut link = keyed(salt);
        let mut block = link.clone();
        for _ in 1..rounds {
            link = keyed(&link);
            for (total, byte) in block.iter_mut().zip(&link) {
                *total ^= byte;
            }
        }
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
}

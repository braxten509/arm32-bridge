//! Takes PKCS#1 v1.5 padding off after the private key operation without telling whether it was right.
//!
//! Used by `super::rsa` where the system's library does not do this itself: Android, and OpenSSL before
//! 3.2. Uses `crate::apple_system::{key_engine, secret_bytes}`.
//!
//! A wrong block gets an answer too, with bytes and a length that only the private key and the encrypted
//! bytes decide. The same input always gets the same answer, so nobody can learn from the answers
//! whether the padding was right (Bleichenbacher's attack).
//!
//! The private operation and the HMAC are the library's. Here the opened block is only sorted, with
//! masks: nothing branches on whether it was good.
//!
//! Main parts, in order: sizes, `message`, the stand-in bytes, and the masks.

use std::hint::black_box;

use crate::apple_system::key_engine;
use crate::apple_system::secret_bytes::SecretBytes;

/// The block type of an encryption.
const ENCRYPTION_BLOCK: usize = 2;
/// The fewest padding bytes a good block has.
const LEAST_PADDING: usize = 8;
/// What a block holds besides its message: `00 02`, the padding and the zero that closes it.
const OVERHEAD: usize = 3 + LEAST_PADDING;
/// What the key for the stand-in answers is derived under.
const KEY_LABEL: &[u8] = b"gamebridge rsa pkcs1 implicit rejection";
/// Bytes of one HMAC-SHA-256.
const CODE_BYTES: usize = 32;

/// The message in `block`, which the private key opened from `cipher`, or the stand-in for a wrong block.
///
/// `block` is as long as the modulus. `None` only when the library cannot make an HMAC, which is
/// found out before the block is looked at.
pub(super) fn message(private_key: &[u8], cipher: &[u8], block: &[u8]) -> Option<SecretBytes> {
    let longest = block.len().checked_sub(OVERHEAD)?;
    let (stand_in, stand_in_length) = stand_in(private_key, cipher, longest)?;

    let mut good = equal(usize::from(block[0]), 0) & equal(usize::from(block[1]), ENCRYPTION_BLOCK);
    let mut found = 0;
    let mut separator = 0;
    for (index, &byte) in block.iter().enumerate().skip(2) {
        let first = equal(usize::from(byte), 0) & !found;
        separator = select(first, index, separator);
        found |= first;
    }
    good &= found & !below(separator, 2 + LEAST_PADDING);

    // Both messages end where the longest possible one ends.
    let mut both = SecretBytes::zeroed(longest);
    for ((out, &real), &other) in both.iter_mut().zip(&block[OVERHEAD..]).zip(stand_in.iter()) {
        *out = select(good, usize::from(real), usize::from(other)) as u8;
    }
    let length = select(good, block.len() - 1 - separator, stand_in_length);
    Some(SecretBytes::copy_of(&both[longest - length..]))
}

/// Bytes and a length of at most `longest`, both from the private key and the encrypted bytes alone.
fn stand_in(private_key: &[u8], cipher: &[u8], longest: usize) -> Option<(SecretBytes, usize)> {
    let key = key_engine::hmac_sha256(KEY_LABEL, private_key)?;
    let code = |counter: u32| key_engine::hmac_sha256(&key, &SecretBytes::concat(&[cipher, &counter.to_be_bytes()]));
    let first = code(0)?;
    let number = u32::from_be_bytes([first[0], first[1], first[2], first[3]]);
    let mut bytes = SecretBytes::zeroed(longest);
    for (counter, chunk) in bytes.chunks_mut(CODE_BYTES).enumerate() {
        let next = code(u32::try_from(counter).ok()? + 1)?;
        chunk.copy_from_slice(&next[..chunk.len()]);
    }
    Some((bytes, number as usize % (longest + 1)))
}

/// All ones when the top bit of `value` is set, else zero.
fn spread_top_bit(value: usize) -> usize {
    black_box(0usize.wrapping_sub(value >> (usize::BITS - 1)))
}

/// All ones when the two are equal, else zero.
fn equal(one: usize, other: usize) -> usize {
    let difference = one ^ other;
    spread_top_bit(!difference & difference.wrapping_sub(1))
}

/// All ones when `one` is less than `other`; both are far below half of what a `usize` holds.
fn below(one: usize, other: usize) -> usize {
    spread_top_bit(one.wrapping_sub(other))
}

/// `yes` where the mask is all ones, `no` where it is zero.
fn select(mask: usize, yes: usize, no: usize) -> usize {
    (yes & mask) | (no & !mask)
}

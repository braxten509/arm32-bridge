//! The RSA paddings of PKCS#1: v1.5, OAEP and PSS.
//!
//! Used by `crate::apple::core_data::security_key` and `super::certificate`. Uses
//! `crate::apple::core_data::crypto::Hash`, `super::{der, rsa}`, and the caller's random bytes.
//!
//! Decryption checks every padding byte before it decides, so the time taken does not say
//! which check failed.
//!
//! Main parts, in order: constants, `digest_info`, the v1.5 blocks, OAEP, PSS, and the mask
//! generator.

use std::hint::black_box;

use crate::apple::core_data::crypto::Hash;

/// DER `DigestInfo` prefixes placed before each hash kind's digest bytes.
pub const MD2_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x02, 0x05, 0x00, 0x04, 0x10,
];
pub const MD5_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05, 0x05, 0x00, 0x04, 0x10,
];
pub const SHA1_PREFIX: &[u8] = &[
    0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
];
const SHA2_PREFIX: [u8; 19] = [
    0x30, 0, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0, 0x05, 0x00, 0x04, 0,
];
/// Minimum overhead in PKCS#1 v1.5 block framing (`00 01`, at least 8 `FF` bytes, `00`).
pub const PKCS1_MIN_OVERHEAD: usize = 11;
/// The block type of a signature.
const SIGNATURE_BLOCK: u8 = 1;
/// The block type of a ciphertext.
const ENCRYPTION_BLOCK: u8 = 2;
/// The last byte of a PSS encoded message.
const PSS_TRAILER: u8 = 0xbc;
/// Zero bytes hashed before the digest and salt in PSS.
const PSS_ZEROS: usize = 8;

/// The DER `DigestInfo` holding `digest`.
pub fn digest_info(hash: Hash, digest: &[u8]) -> Vec<u8> {
    let prefix = match hash {
        Hash::Sha1 => SHA1_PREFIX.to_vec(),
        Hash::Sha224 => sha2_prefix(0x2d, 4, 28),
        Hash::Sha256 => sha2_prefix(0x31, 1, 32),
        Hash::Sha384 => sha2_prefix(0x41, 2, 48),
        Hash::Sha512 => sha2_prefix(0x51, 3, 64),
    };
    [&prefix[..], digest].concat()
}

/// `00 01 FF..FF 00 content`, `size` bytes long, or `None` when the content does not fit.
pub fn signature_block(content: &[u8], size: usize) -> Option<Vec<u8>> {
    if content.len() + PKCS1_MIN_OVERHEAD > size {
        return None;
    }
    let mut block = vec![0x00, SIGNATURE_BLOCK];
    block.resize(size - content.len() - 1, 0xff);
    block.push(0);
    block.extend_from_slice(content);
    Some(block)
}

/// `00 02 random-nonzero 00 message`; `random` fills a buffer and says whether it could.
pub fn encryption_block(message: &[u8], size: usize, random: impl Fn(&mut [u8]) -> bool) -> Option<Vec<u8>> {
    if message.len() + PKCS1_MIN_OVERHEAD > size {
        return None;
    }
    let mut filler = vec![0u8; size - message.len() - 3];
    if !random(&mut filler) {
        return None;
    }
    for byte in &mut filler {
        while *byte == 0 {
            let mut one = [0u8];
            if !random(&mut one) {
                return None;
            }
            *byte = one[0];
        }
    }
    let mut block = vec![0x00, ENCRYPTION_BLOCK];
    block.extend(filler);
    block.push(0);
    block.extend_from_slice(message);
    Some(block)
}

/// The message inside a decrypted v1.5 block.
pub fn open_encryption_block(block: &[u8]) -> Option<Vec<u8>> {
    if block.len() < PKCS1_MIN_OVERHEAD {
        return None;
    }
    let mut good = is_zero(block[0]) & is_zero(block[1] ^ ENCRYPTION_BLOCK);
    let mut found = 0usize;
    let mut separator = 0usize;
    for (i, &byte) in block.iter().enumerate().skip(2) {
        let here = is_zero(byte) & (found ^ 1);
        separator |= i & here.wrapping_neg();
        found |= here;
    }
    good &= found & usize::from(separator >= PKCS1_MIN_OVERHEAD - 1);
    (black_box(good) == 1).then(|| block[separator + 1..].to_vec())
}

/// The OAEP block (SHA-1, empty label) Apple's `kSecPaddingOAEP` makes.
pub fn oaep_block(message: &[u8], size: usize, random: impl Fn(&mut [u8]) -> bool) -> Option<Vec<u8>> {
    let hash = Hash::Sha1;
    let length = hash.length();
    if message.len() + 2 * length + 2 > size {
        return None;
    }
    let mut seed = vec![0u8; length];
    if !random(&mut seed) {
        return None;
    }
    let mut data = hash.digest(&[]);
    data.resize(size - length - 1 - message.len() - 1, 0);
    data.push(1);
    data.extend_from_slice(message);
    apply_mask(hash, &seed, &mut data);
    apply_mask(hash, &data, &mut seed);
    Some([&[0][..], &seed, &data].concat())
}

/// The message inside a decrypted OAEP block.
pub fn open_oaep_block(block: &[u8]) -> Option<Vec<u8>> {
    let hash = Hash::Sha1;
    let length = hash.length();
    if block.len() < 2 * length + 2 {
        return None;
    }
    let mut seed = block[1..=length].to_vec();
    let mut data = block[length + 1..].to_vec();
    apply_mask(hash, &data, &mut seed);
    apply_mask(hash, &seed, &mut data);
    let mut good = is_zero(block[0]);
    for (found, expected) in data.iter().zip(hash.digest(&[])) {
        good &= is_zero(found ^ expected);
    }
    let mut found = 0usize;
    let mut separator = 0usize;
    for (i, &byte) in data.iter().enumerate().skip(length) {
        let here = is_zero(byte ^ 1) & (found ^ 1);
        separator |= i & here.wrapping_neg();
        // Before the separator only zeros may appear.
        good &= found | here | is_zero(byte);
        found |= here;
    }
    good &= found;
    (black_box(good) == 1).then(|| data[separator + 1..].to_vec())
}

/// Checks an opened signature block (as long as the modulus) against `digest`.
pub fn pss_matches(hash: Hash, digest: &[u8], block: &[u8], modulus_bits: usize, salt_length: usize) -> bool {
    let Some(encoded_bits) = modulus_bits.checked_sub(1) else {
        return false;
    };
    let encoded = encoded_bits.div_ceil(8);
    let length = hash.length();
    if digest.len() != length || block.len() < encoded || block[..block.len() - encoded].iter().any(|&byte| byte != 0) {
        return false;
    }
    let message = &block[block.len() - encoded..];
    let unused = 8 * encoded - encoded_bits;
    let top_mask = 0xffu8 >> unused;
    if encoded < length + salt_length + 2 || message[encoded - 1] != PSS_TRAILER || message[0] & !top_mask != 0 {
        return false;
    }
    let mut data = message[..encoded - length - 1].to_vec();
    let outer = &message[encoded - length - 1..encoded - 1];
    apply_mask(hash, outer, &mut data);
    data[0] &= top_mask;
    let separator = data.len() - salt_length - 1;
    if data[..separator].iter().any(|&byte| byte != 0) || data[separator] != 1 {
        return false;
    }
    hash.digest(&[&[0u8; PSS_ZEROS][..], digest, &data[separator + 1..]].concat()) == outer
}

/// Builds a SHA-2 `DigestInfo` prefix from its total length, hash OID index, and digest length.
fn sha2_prefix(total: u8, number: u8, digest: u8) -> Vec<u8> {
    let mut prefix = SHA2_PREFIX.to_vec();
    (prefix[1], prefix[14], prefix[18]) = (total, number, digest);
    prefix
}

/// 1 when the byte is zero, without branching.
fn is_zero(byte: u8) -> usize {
    (usize::from(byte).wrapping_sub(1) >> 8) & 1
}

/// XORs MGF1 of `seed` over `target`.
fn apply_mask(hash: Hash, seed: &[u8], target: &mut [u8]) {
    for (counter, chunk) in target.chunks_mut(hash.length()).enumerate() {
        let mask = hash.digest(&[seed, &(counter as u32).to_be_bytes()].concat());
        for (byte, mask_byte) in chunk.iter_mut().zip(mask) {
            *byte ^= mask_byte;
        }
    }
}

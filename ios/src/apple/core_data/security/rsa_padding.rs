//! The RSA blocks of PKCS#1: v1.5 and PSS signatures, and reading encryption blocks a public key opened.
//!
//! Used by `super::key_signing` and `super::rsa`. Uses `super::der`,
//! `crate::apple::core_data::crypto::Hash` and the caller's random bytes. With a private key the
//! system takes encryption paddings off (`crate::apple_system::key_engine`).
//!
//! Main parts, in order: constants, `digest_info`, the v1.5 blocks, OAEP, PSS, and the mask generator.

use super::der;
use crate::apple::core_data::crypto::Hash;

/// DER `DigestInfo` prefixes placed before each hash kind's digest bytes.
pub const MD2_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x02, 0x05, 0x00, 0x04, 0x10,
];
pub const MD5_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05, 0x05, 0x00, 0x04, 0x10,
];
/// Minimum overhead in PKCS#1 v1.5 block framing (`00 01`, at least 8 `FF` bytes, `00`).
pub const PKCS1_MIN_OVERHEAD: usize = 11;
/// The block type of a signature.
const SIGNATURE_BLOCK: u8 = 1;
/// The last byte of a PSS encoded message.
const PSS_TRAILER: u8 = 0xbc;
/// Zero bytes hashed before the digest and salt in PSS.
const PSS_ZEROS: usize = 8;
/// The block type of an encryption, and the fewest padding bytes it has.
const ENCRYPTION_BLOCK: u8 = 2;
const LEAST_PADDING: usize = 8;

/// The DER `DigestInfo` holding `digest`. Its length is written as it is, right for the hash or not.
pub fn digest_info(hash: Hash, digest: &[u8]) -> Vec<u8> {
    let identifier: &[u8] = match hash {
        Hash::Sha1 => &[0x2b, 0x0e, 0x03, 0x02, 0x1a],
        Hash::Sha224 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04],
        Hash::Sha256 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
        Hash::Sha384 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
        Hash::Sha512 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
    };
    let mut algorithm = der::element(der::OBJECT_ID, identifier);
    algorithm.extend_from_slice(&[0x05, 0x00]);
    let mut body = der::element(der::SEQUENCE, &algorithm);
    body.extend(der::element(der::OCTET_STRING, digest));
    der::element(der::SEQUENCE, &body)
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

/// The message of a v1.5 encryption block, `00 02 nonzero.. 00 message`.
pub fn encrypted_message(block: &[u8]) -> Option<Vec<u8>> {
    let rest = block.strip_prefix(&[0, ENCRYPTION_BLOCK])?;
    let end = rest.iter().position(|&byte| byte == 0)?;
    (end >= LEAST_PADDING).then(|| rest[end + 1..].to_vec())
}

/// The message of an OAEP block with an empty label, masked with the same hash.
pub fn oaep_message(hash: Hash, block: &[u8]) -> Option<Vec<u8>> {
    let length = hash.length();
    if block.len() < 2 * length + 2 || block[0] != 0 {
        return None;
    }
    let (seed, data) = block[1..].split_at(length);
    let (mut seed, mut data) = (seed.to_vec(), data.to_vec());
    apply_mask(hash, &data, &mut seed);
    apply_mask(hash, &seed, &mut data);
    if data[..length] != hash.digest(&[])[..] {
        return None;
    }
    let rest = &data[length..];
    let start = rest.iter().position(|&byte| byte != 0)?;
    (rest[start] == 1).then(|| rest[start + 1..].to_vec())
}

/// A PSS block as long as the modulus for `digest`, with a salt as long as the digest.
///
/// `random` fills a buffer and says whether it could. `None` when the key is too short for the hash.
pub fn pss_block(
    hash: Hash,
    digest: &[u8],
    modulus_bits: usize,
    random: impl Fn(&mut [u8]) -> bool,
) -> Option<Vec<u8>> {
    let encoded_bits = modulus_bits.checked_sub(1)?;
    let encoded = encoded_bits.div_ceil(8);
    let length = hash.length();
    if digest.len() != length {
        return None;
    }
    let zeros = encoded.checked_sub(2 * length + 2)?;
    let mut salt = vec![0u8; length];
    if !random(&mut salt) {
        return None;
    }
    let outer = hash.digest(&[&[0u8; PSS_ZEROS][..], digest, &salt].concat());
    let mut data = vec![0u8; zeros];
    data.push(1);
    data.extend(salt);
    apply_mask(hash, &outer, &mut data);
    data[0] &= 0xffu8 >> (8 * encoded - encoded_bits);
    let mut block = vec![0u8; modulus_bits.div_ceil(8) - encoded];
    block.extend(data);
    block.extend(outer);
    block.push(PSS_TRAILER);
    Some(block)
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

/// XORs MGF1 of `seed` over `target`.
fn apply_mask(hash: Hash, seed: &[u8], target: &mut [u8]) {
    for (counter, chunk) in target.chunks_mut(hash.length()).enumerate() {
        let mask = hash.digest(&[seed, &(counter as u32).to_be_bytes()].concat());
        for (byte, mask_byte) in chunk.iter_mut().zip(mask) {
            *byte ^= mask_byte;
        }
    }
}

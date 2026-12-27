//! Cryptographic primitives of Apple Encrypted Archives: HKDF, the salted HMAC, scrypt, AES-CTR and P-256.
//!
//! Used by the `super::encryption_*` files. Uses `aes`, `p256`, `subtle` to compare, `zeroize` to wipe
//! keys, and `crate::apple::core_data::crypto::{pbkdf2, Hash}`. The project has no scrypt crate.
//!
//! Main parts, in order: lengths and limits, HKDF-SHA256 and the salted HMAC, RFC 7914 scrypt,
//! AES-256-CTR, constant-time equality, kernel randomness, the MurmurHash checksum, and NIST P-256
//! keys and DER signatures.

use crate::apple::core_data::crypto::{pbkdf2, Hash};
use aes::cipher::{BlockEncrypt, KeyInit};
use aes::Aes256;
use p256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use std::sync::{Mutex, PoisonError};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Bytes of an HMAC-SHA256.
pub(super) const MAC_LENGTH: usize = 32;
/// Bytes of an AES-256 key, and of every key other keys are made from.
pub(super) const KEY_LENGTH: usize = 32;
/// Bytes of an AES counter block.
pub(super) const NONCE_LENGTH: usize = 16;
/// Bytes of a key that seals data: its HMAC key, its AES key and the first counter block.
pub(super) const KEY_BUNDLE_LENGTH: usize = MAC_LENGTH + KEY_LENGTH + NONCE_LENGTH;
/// Bytes of the random salt of one archive.
pub(super) const SALT_LENGTH: usize = 32;
/// Bytes of a P-256 public key in the X9.63 form, `04 X Y`.
pub(super) const PUBLIC_KEY_LENGTH: usize = 65;
/// Bytes of one of the two numbers of a P-256 signature.
const NUMBER_LENGTH: usize = 32;
/// The DER tags of a sequence and of a whole number.
const DER_SEQUENCE: u8 = 0x30;
const DER_INTEGER: u8 = 0x02;
/// MurmurHash64A's multiplier and shift.
const MURMUR_FACTOR: u64 = 0xC6A4_A793_5BD1_E995;
const MURMUR_SHIFT: u32 = 47;

/// Most memory one scrypt table may take: the strongest of the four strengths of the format.
const SCRYPT_MEMORY_LIMIT: u64 = 1 << 30;
/// Most block mixing one scrypt derivation may do, counted as cost times block size times parallelism.
const SCRYPT_WORK_LIMIT: u64 = 1 << 23;
/// Held while a derivation has its memory, so that many callers at once take no more than one does.
static SCRYPT_TURN: Mutex<()> = Mutex::new(());

/// Derives `length` key bytes with RFC 5869 HKDF-SHA256.
pub(super) fn hkdf_sha256(salt: &[u8], input: &[u8], info: &[u8], length: usize) -> Zeroizing<Vec<u8>> {
    let extracted = Zeroizing::new(Hash::Sha256.hmac(salt, input));
    // Room for whole blocks, so that growing never leaves a copy of a key behind.
    let mut output = Zeroizing::new(Vec::with_capacity(length.next_multiple_of(MAC_LENGTH)));
    let mut previous = Zeroizing::new(Vec::new());
    let mut counter = 1u8;
    while output.len() < length {
        let mut block_input = Zeroizing::new(Vec::with_capacity(previous.len() + info.len() + 1));
        block_input.extend_from_slice(&previous);
        block_input.extend_from_slice(info);
        block_input.push(counter);
        previous = Zeroizing::new(Hash::Sha256.hmac(&extracted, &block_input));
        output.extend_from_slice(&previous);
        counter = counter.wrapping_add(1);
    }
    output.truncate(length);
    output
}

/// The HMAC that guards every part of an archive but its padding: over the salt, the data and the salt's length.
pub(super) fn salted_tag(key: &[u8], data: &[u8], salt: &[u8]) -> Vec<u8> {
    let mut covered = Vec::with_capacity(salt.len() + data.len() + 8);
    covered.extend_from_slice(salt);
    covered.extend_from_slice(data);
    covered.extend_from_slice(&(salt.len() as u64).to_le_bytes());
    Hash::Sha256.hmac(key, &covered)
}

/// Derives `output_length` bytes from `password` and `salt` using RFC 7914 scrypt.
pub(super) fn scrypt_derive(
    password: &[u8],
    salt: &[u8],
    cost_log2: u8,
    block_size: usize,
    parallelism: usize,
    output_length: usize,
) -> Option<Zeroizing<Vec<u8>>> {
    if cost_log2 == 0 || block_size == 0 || parallelism == 0 {
        return None;
    }
    let cost = 1usize.checked_shl(u32::from(cost_log2))?;
    let chunk_bytes = 128usize.checked_mul(block_size)?;
    let total_bytes = chunk_bytes.checked_mul(parallelism)?;
    let table_bytes = cost.checked_mul(chunk_bytes)?;
    let work = cost.checked_mul(block_size)?.checked_mul(parallelism)?;
    let memory = table_bytes.max(total_bytes);
    if memory as u64 > SCRYPT_MEMORY_LIMIT || work as u64 > SCRYPT_WORK_LIMIT {
        return None;
    }
    let _turn = SCRYPT_TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut blocks = Zeroizing::new(zeroed_bytes(total_bytes)?);
    let mut scratch = Zeroizing::new(zeroed_bytes(chunk_bytes)?);
    let mut table = Zeroizing::new(zeroed_bytes(table_bytes)?);
    pbkdf2(Hash::Sha256, password, salt, 1, &mut blocks);
    for chunk in blocks.chunks_exact_mut(chunk_bytes) {
        scrypt_ro_mix(chunk, block_size, cost, &mut scratch, &mut table);
    }

    let mut derived = Zeroizing::new(zeroed_bytes(output_length)?);
    pbkdf2(Hash::Sha256, password, &blocks, 1, &mut derived);
    Some(derived)
}

/// A block of zero bytes, or nothing when the host has no room for it.
fn zeroed_bytes(length: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).ok()?;
    bytes.resize(length, 0);
    Some(bytes)
}

fn scrypt_ro_mix(block: &mut [u8], block_size: usize, cost: usize, scratch: &mut [u8], table: &mut [u8]) {
    let chunk_bytes = block.len();
    for step in 0..cost {
        let start = step * chunk_bytes;
        table[start..start + chunk_bytes].copy_from_slice(block);
        scrypt_block_mix(block, scratch, block_size);
        block.copy_from_slice(scratch);
    }
    let mask = cost - 1;
    let last_offset = (2 * block_size - 1) * 64;
    for _ in 0..cost {
        let index_word = u64::from_le_bytes(block[last_offset..last_offset + 8].try_into().unwrap());
        let picked = (index_word as usize) & mask;
        let start = picked * chunk_bytes;
        for (slot, stored) in block.iter_mut().zip(&table[start..start + chunk_bytes]) {
            *slot ^= *stored;
        }
        scrypt_block_mix(block, scratch, block_size);
        block.copy_from_slice(scratch);
    }
}

fn scrypt_block_mix(input: &[u8], output: &mut [u8], block_size: usize) {
    let half_count = block_size;
    let total_subblocks = 2 * block_size;
    let mut running = [0u8; 64];
    running.copy_from_slice(&input[(total_subblocks - 1) * 64..total_subblocks * 64]);
    for index in 0..total_subblocks {
        let slice = &input[index * 64..(index + 1) * 64];
        for (slot, byte) in running.iter_mut().zip(slice.iter()) {
            *slot ^= *byte;
        }
        salsa20_eight_core(&mut running);
        let destination_index = if index % 2 == 0 {
            index / 2
        } else {
            half_count + (index / 2)
        };
        output[destination_index * 64..(destination_index + 1) * 64].copy_from_slice(&running);
    }
}

fn salsa20_eight_core(block: &mut [u8; 64]) {
    let mut state = [0u32; 16];
    for (slot, chunk) in state.iter_mut().zip(block.chunks_exact(4)) {
        *slot = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    let mut working = state;
    for _ in 0..4 {
        working[4] ^= working[0].wrapping_add(working[12]).rotate_left(7);
        working[8] ^= working[4].wrapping_add(working[0]).rotate_left(9);
        working[12] ^= working[8].wrapping_add(working[4]).rotate_left(13);
        working[0] ^= working[12].wrapping_add(working[8]).rotate_left(18);

        working[9] ^= working[5].wrapping_add(working[1]).rotate_left(7);
        working[13] ^= working[9].wrapping_add(working[5]).rotate_left(9);
        working[1] ^= working[13].wrapping_add(working[9]).rotate_left(13);
        working[5] ^= working[1].wrapping_add(working[13]).rotate_left(18);

        working[14] ^= working[10].wrapping_add(working[6]).rotate_left(7);
        working[2] ^= working[14].wrapping_add(working[10]).rotate_left(9);
        working[6] ^= working[2].wrapping_add(working[14]).rotate_left(13);
        working[10] ^= working[6].wrapping_add(working[2]).rotate_left(18);

        working[3] ^= working[15].wrapping_add(working[11]).rotate_left(7);
        working[7] ^= working[3].wrapping_add(working[15]).rotate_left(9);
        working[11] ^= working[7].wrapping_add(working[3]).rotate_left(13);
        working[15] ^= working[11].wrapping_add(working[7]).rotate_left(18);

        working[1] ^= working[0].wrapping_add(working[3]).rotate_left(7);
        working[2] ^= working[1].wrapping_add(working[0]).rotate_left(9);
        working[3] ^= working[2].wrapping_add(working[1]).rotate_left(13);
        working[0] ^= working[3].wrapping_add(working[2]).rotate_left(18);

        working[6] ^= working[5].wrapping_add(working[4]).rotate_left(7);
        working[7] ^= working[6].wrapping_add(working[5]).rotate_left(9);
        working[4] ^= working[7].wrapping_add(working[6]).rotate_left(13);
        working[5] ^= working[4].wrapping_add(working[7]).rotate_left(18);

        working[11] ^= working[10].wrapping_add(working[9]).rotate_left(7);
        working[8] ^= working[11].wrapping_add(working[10]).rotate_left(9);
        working[9] ^= working[8].wrapping_add(working[11]).rotate_left(13);
        working[10] ^= working[9].wrapping_add(working[8]).rotate_left(18);

        working[12] ^= working[15].wrapping_add(working[14]).rotate_left(7);
        working[13] ^= working[12].wrapping_add(working[15]).rotate_left(9);
        working[14] ^= working[13].wrapping_add(working[12]).rotate_left(13);
        working[15] ^= working[14].wrapping_add(working[13]).rotate_left(18);
    }
    for index in 0..16 {
        let sum = state[index].wrapping_add(working[index]).to_le_bytes();
        block[index * 4..(index + 1) * 4].copy_from_slice(&sum);
    }
}

/// Applies AES-256-CTR keystream XOR in place to `data`.
pub(super) fn aes_counter_xor(key: &[u8], nonce: &[u8], data: &mut [u8]) {
    let Ok(cipher) = Aes256::new_from_slice(key) else {
        return;
    };
    let mut counter = [0u8; 16];
    let copy_length = nonce.len().min(16);
    counter[..copy_length].copy_from_slice(&nonce[..copy_length]);
    for chunk in data.chunks_mut(16) {
        let mut keystream = aes::Block::from(counter);
        cipher.encrypt_block(&mut keystream);
        for (slot, mask) in chunk.iter_mut().zip(keystream.iter()) {
            *slot ^= *mask;
        }
        for byte in counter.iter_mut().rev() {
            let (next, overflow) = byte.overflowing_add(1);
            *byte = next;
            if !overflow {
                break;
            }
        }
    }
}

/// Compares two equal-length tags in constant time.
pub(super) fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    left.ct_eq(right).into()
}

/// Reads `count` cryptographically random bytes from the host kernel, failing on short read or error.
pub(super) fn random_bytes(count: usize) -> Option<Vec<u8>> {
    let mut bytes = zeroed_bytes(count)?;
    let mut filled = 0usize;
    while filled < count {
        let written =
            unsafe { libc::getrandom(bytes.as_mut_ptr().add(filled) as *mut libc::c_void, count - filled, 0) };
        if written < 0 {
            let error = unsafe { *crate::apple_system::host_errno() };
            if error == libc::EINTR {
                continue;
            }
            return None;
        }
        if written == 0 {
            return None;
        }
        filled += written as usize;
    }
    Some(bytes)
}

/// MurmurHash64A, the eight-byte checksum of the second checksum mode.
pub(super) fn murmur_checksum(data: &[u8], seed: u64) -> [u8; 8] {
    let mut hash = seed ^ (data.len() as u64).wrapping_mul(MURMUR_FACTOR);
    let mut words = data.chunks_exact(8);
    for word in &mut words {
        let mut mixed = little_word(word).wrapping_mul(MURMUR_FACTOR);
        mixed ^= mixed >> MURMUR_SHIFT;
        hash = (hash ^ mixed.wrapping_mul(MURMUR_FACTOR)).wrapping_mul(MURMUR_FACTOR);
    }
    if !words.remainder().is_empty() {
        hash = (hash ^ little_word(words.remainder())).wrapping_mul(MURMUR_FACTOR);
    }
    hash ^= hash >> MURMUR_SHIFT;
    hash = hash.wrapping_mul(MURMUR_FACTOR);
    (hash ^ (hash >> MURMUR_SHIFT)).to_le_bytes()
}

/// Up to eight bytes as a little-endian number.
fn little_word(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |word, byte| word << 8 | u64::from(*byte))
}

/// The X9.63 form of a public key in any form `parse_curve_public` takes.
pub(super) fn standard_public_key(public_bytes: &[u8]) -> Option<Vec<u8>> {
    let public = parse_curve_public(public_bytes)?;
    Some(public.to_sec1_point(false).as_bytes().to_vec())
}

/// Derives an uncompressed X9.63 public key from a private scalar or X9.63 secret key.
pub(super) fn public_from_curve_secret(private_bytes: &[u8]) -> Option<Vec<u8>> {
    let secret = parse_curve_secret(private_bytes)?;
    Some(secret.public_key().to_sec1_point(false).as_bytes().to_vec())
}

/// Generates a fresh ephemeral NIST elliptic-curve key pair and computes ECDH with `peer_bytes`.
pub(super) fn ephemeral_curve_agreement(peer_bytes: &[u8]) -> Option<(Vec<u8>, Zeroizing<Vec<u8>>)> {
    let peer = parse_curve_public(peer_bytes)?;
    let secret = generate_curve_secret()?;
    let ephemeral_public = secret.public_key().to_sec1_point(false).as_bytes().to_vec();
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    Some((ephemeral_public, Zeroizing::new(shared.raw_secret_bytes().to_vec())))
}

/// Computes ECDH shared secret from `private_bytes` and `peer_bytes`.
pub(super) fn curve_agreement(private_bytes: &[u8], peer_bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let secret = parse_curve_secret(private_bytes)?;
    let peer = parse_curve_public(peer_bytes)?;
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    Some(Zeroizing::new(shared.raw_secret_bytes().to_vec()))
}

fn generate_curve_secret() -> Option<SecretKey> {
    for _ in 0..16 {
        let candidate = Zeroizing::new(random_bytes(32)?);
        if let Ok(secret) = SecretKey::from_slice(&candidate) {
            return Some(secret);
        }
    }
    None
}

/// Parses a 32-byte raw scalar or 97-byte X9.63 private key.
pub(super) fn parse_curve_secret(bytes: &[u8]) -> Option<SecretKey> {
    let scalar = if bytes.len() == 97 && bytes[0] == 4 {
        &bytes[65..97]
    } else if bytes.len() == 32 {
        bytes
    } else {
        return None;
    };
    SecretKey::from_slice(scalar).ok()
}

/// Parses a 65-byte uncompressed X9.63 point or 64-byte raw X||Y public key.
pub(super) fn parse_curve_public(bytes: &[u8]) -> Option<PublicKey> {
    if bytes.len() == 65 && bytes[0] == 4 {
        PublicKey::from_sec1_bytes(bytes).ok()
    } else if bytes.len() == 64 {
        let mut marked = Vec::with_capacity(65);
        marked.push(4);
        marked.extend_from_slice(bytes);
        PublicKey::from_sec1_bytes(&marked).ok()
    } else {
        None
    }
}

/// Signs a 32-byte prehashed digest with ECDSA using `private_bytes`, as a DER `{ r, s }`.
pub(super) fn sign_curve(private_bytes: &[u8], digest: &[u8]) -> Option<Vec<u8>> {
    let secret = parse_curve_secret(private_bytes)?;
    let key = SigningKey::from(secret);
    let signature: Signature = key.sign_prehash(digest).ok()?;
    let numbers = signature.to_bytes();
    let (first, second) = numbers.split_at(NUMBER_LENGTH);
    let mut body = der_number(first);
    body.extend(der_number(second));
    let mut encoded = vec![DER_SEQUENCE, body.len() as u8];
    encoded.extend(body);
    Some(encoded)
}

/// Verifies a DER ECDSA signature over `digest` using `public_bytes`. Bytes after the signature are ignored.
pub(super) fn verify_curve(public_bytes: &[u8], digest: &[u8], signature_bytes: &[u8]) -> bool {
    let Some(public) = parse_curve_public(public_bytes) else {
        return false;
    };
    let Some(numbers) = signature_numbers(signature_bytes) else {
        return false;
    };
    let Ok(signature) = Signature::from_slice(&numbers) else {
        return false;
    };
    VerifyingKey::from(public).verify_prehash(digest, &signature).is_ok()
}

/// One positive whole number in DER.
fn der_number(number: &[u8]) -> Vec<u8> {
    let start = number.iter().position(|byte| *byte != 0).unwrap_or(number.len() - 1);
    let digits = &number[start..];
    let sign_byte = digits[0] & 0x80 != 0;
    let mut encoded = vec![DER_INTEGER, (digits.len() + usize::from(sign_byte)) as u8];
    if sign_byte {
        encoded.push(0);
    }
    encoded.extend_from_slice(digits);
    encoded
}

/// The two numbers of a short DER signature, side by side at their full length.
fn signature_numbers(encoded: &[u8]) -> Option<[u8; 2 * NUMBER_LENGTH]> {
    let (&[DER_SEQUENCE, length], rest) = encoded.split_first_chunk::<2>()? else {
        return None;
    };
    let mut body = rest.get(..usize::from(length))?;
    let mut numbers = [0u8; 2 * NUMBER_LENGTH];
    for half in numbers.chunks_exact_mut(NUMBER_LENGTH) {
        let (&[DER_INTEGER, size], after) = body.split_first_chunk::<2>()? else {
            return None;
        };
        let mut digits = after.get(..usize::from(size))?;
        body = &after[usize::from(size)..];
        while digits.len() > NUMBER_LENGTH && digits[0] == 0 {
            digits = &digits[1..];
        }
        let room = half.len().checked_sub(digits.len())?;
        half[room..].copy_from_slice(digits);
    }
    body.is_empty().then_some(numbers)
}

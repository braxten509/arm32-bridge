//! Cryptographic primitives, RFC 7914 scrypt, and `AEA1` container framing for Apple Encrypted Archives.
//!
//! Used by `super::encryption` and `super::encryption_streams`. Uses `aes`, `p256`, and
//! `crate::apple::core_data::crypto::{pbkdf2, Hash}`.
//!
//! Main parts, in order: `AEA1` prologue constants and parser, HKDF-SHA256, RFC 7914 scrypt,
//! AES-256-CTR and constant-time equality, kernel randomness, and NIST P-256 helpers.

use crate::apple::core_data::crypto::{pbkdf2, Hash};
use aes::cipher::{BlockEncrypt, KeyInit};
use aes::Aes256;
use p256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};

pub(super) const CONTAINER_MAGIC: [u8; 4] = *b"AEA1";
pub(super) const PROLOGUE_LENGTH: usize = 12;
pub(super) const ROOT_HEADER_LENGTH: usize = 48;
pub(super) const SIGNATURE_LENGTH: usize = 64;
pub(super) const SIGNATURE_SLOT_LENGTH: usize = 128;
pub(super) const MAC_LENGTH: usize = 32;
pub(super) const KEY_LENGTH: usize = 32;
pub(super) const NONCE_LENGTH: usize = 16;
pub(super) const KEY_BUNDLE_LENGTH: usize = MAC_LENGTH + KEY_LENGTH + NONCE_LENGTH;
pub(super) const SALT_LENGTH: usize = 32;
pub(super) const EPHEMERAL_PUBLIC_LENGTH: usize = 65;

/// Most memory one scrypt table may take. The strength comes from the file, and this is room for a cost of
/// 2 to the power 20 at block size 8, five steps above what our writer uses.
const SCRYPT_MEMORY_LIMIT: u64 = 1 << 30;
/// Most block mixing one scrypt derivation may do, counted as cost times block size times parallelism.
const SCRYPT_WORK_LIMIT: u64 = 1 << 23;

pub(super) struct ParsedContainer {
    pub(super) profile: u32,
    pub(super) scrypt_strength: u8,
    pub(super) authentication_data: Vec<u8>,
    pub(super) salt: Vec<u8>,
    pub(super) ephemeral_public_key: Vec<u8>,
    pub(super) signature_offset: Option<usize>,
    pub(super) signature: [u8; SIGNATURE_LENGTH],
    pub(super) root_header: [u8; ROOT_HEADER_LENGTH],
    pub(super) root_header_mac: [u8; MAC_LENGTH],
    pub(super) root_authenticated_prefix_end: usize,
    pub(super) clusters_offset: usize,
    pub(super) total_size: usize,
}

/// Returns whether `profile` carries an ECDSA P-256 signature slot in its `AEA1` header.
pub(super) fn profile_has_signature(profile: u32) -> bool {
    matches!(profile, 0 | 2 | 4)
}

/// Returns whether `profile` carries an ECDHE P-256 ephemeral public key in its `AEA1` header.
pub(super) fn profile_has_ephemeral_key(profile: u32) -> bool {
    matches!(profile, 3 | 4)
}

/// Parses the `AEA1` prologue, authentication data, key material, and encrypted root header.
pub(super) fn parse_container(bytes: &[u8]) -> Option<ParsedContainer> {
    if bytes.len() < PROLOGUE_LENGTH || bytes[..4] != CONTAINER_MAGIC {
        return None;
    }
    let profile_word = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let profile = profile_word & 0x00FF_FFFF;
    let scrypt_strength = (profile_word >> 24) as u8;
    if profile > 5 {
        return None;
    }
    let auth_length = u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
    let mut cursor = PROLOGUE_LENGTH;
    let authentication_data = bytes.get(cursor..cursor.checked_add(auth_length)?)?.to_vec();
    cursor += auth_length;

    let mut signature_offset = None;
    let mut signature = [0u8; SIGNATURE_LENGTH];
    if profile_has_signature(profile) {
        let slot = bytes.get(cursor..cursor.checked_add(SIGNATURE_SLOT_LENGTH)?)?;
        signature_offset = Some(cursor);
        signature.copy_from_slice(&slot[..SIGNATURE_LENGTH]);
        cursor += SIGNATURE_SLOT_LENGTH;
    }

    let ephemeral_public_key = if profile_has_ephemeral_key(profile) {
        let slice = bytes
            .get(cursor..cursor.checked_add(EPHEMERAL_PUBLIC_LENGTH)?)?
            .to_vec();
        cursor += EPHEMERAL_PUBLIC_LENGTH;
        slice
    } else {
        Vec::new()
    };

    let salt = bytes.get(cursor..cursor.checked_add(SALT_LENGTH)?)?.to_vec();
    cursor += SALT_LENGTH;

    let root_authenticated_prefix_end = cursor;
    let mut root_header = [0u8; ROOT_HEADER_LENGTH];
    root_header.copy_from_slice(bytes.get(cursor..cursor.checked_add(ROOT_HEADER_LENGTH)?)?);
    cursor += ROOT_HEADER_LENGTH;

    let mut root_header_mac = [0u8; MAC_LENGTH];
    root_header_mac.copy_from_slice(bytes.get(cursor..cursor.checked_add(MAC_LENGTH)?)?);
    cursor += MAC_LENGTH;

    Some(ParsedContainer {
        profile,
        scrypt_strength,
        authentication_data,
        salt,
        ephemeral_public_key,
        signature_offset,
        signature,
        root_header,
        root_header_mac,
        root_authenticated_prefix_end,
        clusters_offset: cursor,
        total_size: bytes.len(),
    })
}

/// Derives `length` key bytes with RFC 5869 HKDF-SHA256.
pub(super) fn hkdf_sha256(salt: &[u8], input: &[u8], info: &[u8], length: usize) -> Vec<u8> {
    let extracted = Hash::Sha256.hmac(salt, input);
    let mut output = Vec::with_capacity(length);
    let mut previous: Vec<u8> = Vec::new();
    let mut counter = 1u8;
    while output.len() < length {
        let mut block_input = previous.clone();
        block_input.extend_from_slice(info);
        block_input.push(counter);
        previous = Hash::Sha256.hmac(&extracted, &block_input);
        output.extend_from_slice(&previous);
        counter = counter.wrapping_add(1);
    }
    output.truncate(length);
    output
}

/// Splits an 80-byte HKDF key bundle into `(mac_key, aes_key, nonce)`.
pub(super) fn split_key_bundle(bundle: &[u8]) -> ([u8; MAC_LENGTH], [u8; KEY_LENGTH], [u8; NONCE_LENGTH]) {
    let mut mac_key = [0u8; MAC_LENGTH];
    let mut aes_key = [0u8; KEY_LENGTH];
    let mut nonce = [0u8; NONCE_LENGTH];
    mac_key.copy_from_slice(&bundle[..MAC_LENGTH]);
    aes_key.copy_from_slice(&bundle[MAC_LENGTH..MAC_LENGTH + KEY_LENGTH]);
    nonce.copy_from_slice(&bundle[MAC_LENGTH + KEY_LENGTH..KEY_BUNDLE_LENGTH]);
    (mac_key, aes_key, nonce)
}

/// Derives `output_length` bytes from `password` and `salt` using RFC 7914 scrypt.
pub(super) fn scrypt_derive(
    password: &[u8],
    salt: &[u8],
    cost_log2: u8,
    block_size: usize,
    parallelism: usize,
    output_length: usize,
) -> Option<Vec<u8>> {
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
    let mut blocks = zeroed_bytes(total_bytes)?;
    let mut scratch = zeroed_bytes(chunk_bytes)?;
    let mut table = zeroed_bytes(table_bytes)?;
    pbkdf2(Hash::Sha256, password, salt, 1, &mut blocks);
    for chunk in blocks.chunks_exact_mut(chunk_bytes) {
        scrypt_ro_mix(chunk, block_size, cost, &mut scratch, &mut table);
    }

    let mut derived = vec![0u8; output_length];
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
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (first, second) in left.iter().zip(right.iter()) {
        difference |= first ^ second;
    }
    difference == 0
}

/// Reads `count` cryptographically random bytes from the host kernel, failing on short read or error.
pub(super) fn random_bytes(count: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; count];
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

/// Derives an uncompressed X9.63 public key from a private scalar or X9.63 secret key.
pub(super) fn public_from_curve_secret(private_bytes: &[u8]) -> Option<Vec<u8>> {
    let secret = parse_curve_secret(private_bytes)?;
    Some(secret.public_key().to_sec1_point(false).as_bytes().to_vec())
}

/// Generates a fresh ephemeral NIST elliptic-curve key pair and computes ECDH with `peer_bytes`.
pub(super) fn ephemeral_curve_agreement(peer_bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let peer = parse_curve_public(peer_bytes)?;
    let secret = generate_curve_secret()?;
    let ephemeral_public = secret.public_key().to_sec1_point(false).as_bytes().to_vec();
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    Some((ephemeral_public, shared.raw_secret_bytes().to_vec()))
}

/// Computes ECDH shared secret from `private_bytes` and `peer_bytes`.
pub(super) fn curve_agreement(private_bytes: &[u8], peer_bytes: &[u8]) -> Option<Vec<u8>> {
    let secret = parse_curve_secret(private_bytes)?;
    let peer = parse_curve_public(peer_bytes)?;
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), peer.as_affine());
    Some(shared.raw_secret_bytes().to_vec())
}

fn generate_curve_secret() -> Option<SecretKey> {
    for _ in 0..16 {
        let candidate = random_bytes(32)?;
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

/// Signs a 32-byte prehashed digest with ECDSA using `private_bytes`.
pub(super) fn sign_curve(private_bytes: &[u8], digest: &[u8]) -> Option<[u8; SIGNATURE_LENGTH]> {
    let secret = parse_curve_secret(private_bytes)?;
    let key = SigningKey::from(secret);
    let signature: Signature = key.sign_prehash(digest).ok()?;
    let mut output = [0u8; SIGNATURE_LENGTH];
    output.copy_from_slice(&signature.to_bytes());
    Some(output)
}

/// Verifies a 64-byte ECDSA signature over `digest` using `public_bytes`.
pub(super) fn verify_curve(public_bytes: &[u8], digest: &[u8], signature_bytes: &[u8]) -> bool {
    let Some(public) = parse_curve_public(public_bytes) else {
        return false;
    };
    let verifying = VerifyingKey::from(public);
    let Ok(signature) = Signature::from_slice(signature_bytes) else {
        return false;
    };
    verifying.verify_prehash(digest, &signature).is_ok()
}

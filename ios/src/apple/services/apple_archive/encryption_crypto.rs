//! Cryptographic primitives and container framing for Apple Encrypted Archives (`AEA*`).
//!
//! Used by `super::encryption`. Uses `aes`, `cipher`, `p256`, and
//! `crate::apple::core_data::crypto::Hash`.
//!
//! Main parts, in order: container constants and parser, HKDF and AES-CTR helpers,
//! constant-time equality and randomness, and elliptic-curve key and signature helpers.

use crate::apple::core_data::crypto::Hash;
use aes::cipher::{BlockEncrypt, KeyInit};
use aes::Aes256;
use p256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};

pub(super) const CONTAINER_MAGIC: [u8; 4] = *b"AEA1";
pub(super) const SIGNATURE_LENGTH: usize = 64;
pub(super) const MAC_LENGTH: usize = 32;
pub(super) const KEY_LENGTH: usize = 32;
pub(super) const SALT_LENGTH: usize = 32;

pub(super) struct ParsedContainer {
    pub(super) profile: u32,
    pub(super) authentication_data: Vec<u8>,
    pub(super) salt: Vec<u8>,
    pub(super) ephemeral_public_key: Vec<u8>,
    pub(super) encrypted_attributes: Vec<u8>,
    pub(super) header_end: usize,
    pub(super) signature_offset: usize,
    pub(super) signature: [u8; SIGNATURE_LENGTH],
    pub(super) tag: [u8; MAC_LENGTH],
    pub(super) payload: Vec<u8>,
    pub(super) total_size: usize,
}

/// Parses an encrypted container buffer into its authenticated header, signature, MAC, and payload.
pub(super) fn parse_container(bytes: &[u8]) -> Option<ParsedContainer> {
    if bytes.len() < 8 || bytes[..4] != CONTAINER_MAGIC {
        return None;
    }
    let mut cursor = 4usize;
    let take_word = |offset: &mut usize| -> Option<u32> {
        let value = u32::from_le_bytes(bytes.get(*offset..*offset + 4)?.try_into().ok()?);
        *offset += 4;
        Some(value)
    };
    let take_slice = |offset: &mut usize| -> Option<Vec<u8>> {
        let length = take_word(offset)? as usize;
        let slice = bytes.get(*offset..*offset + length)?.to_vec();
        *offset += length;
        Some(slice)
    };
    let profile = take_word(&mut cursor)?;
    let authentication_data = take_slice(&mut cursor)?;
    let salt = take_slice(&mut cursor)?;
    let ephemeral_public_key = take_slice(&mut cursor)?;
    let encrypted_attributes = take_slice(&mut cursor)?;
    let payload_length = u64::from_le_bytes(bytes.get(cursor..cursor + 8)?.try_into().ok()?) as usize;
    cursor += 8;
    let header_end = cursor;
    let signature_offset = cursor;
    let mut signature = [0u8; SIGNATURE_LENGTH];
    signature.copy_from_slice(bytes.get(cursor..cursor + SIGNATURE_LENGTH)?);
    cursor += SIGNATURE_LENGTH;
    let mut tag = [0u8; MAC_LENGTH];
    tag.copy_from_slice(bytes.get(cursor..cursor + MAC_LENGTH)?);
    cursor += MAC_LENGTH;
    let payload = bytes.get(cursor..cursor + payload_length)?.to_vec();
    Some(ParsedContainer {
        profile,
        authentication_data,
        salt,
        ephemeral_public_key,
        encrypted_attributes,
        header_end,
        signature_offset,
        signature,
        tag,
        payload,
        total_size: cursor + payload_length,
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

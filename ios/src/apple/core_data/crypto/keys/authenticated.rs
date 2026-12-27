//! Ciphers that also prove nothing was changed: AES-GCM and ChaCha20-Poly1305.
//!
//! Used by `super::register`. Uses the `aes`, `ghash` and `chacha20poly1305` crates and `super::same_bytes`.
//!
//! Main parts, in order: `register`, AES-GCM, ChaCha20-Poly1305, and the entry point.

use aes::{Aes128, Aes192, Aes256};
use chacha20poly1305::aead::AeadInOut;
use chacha20poly1305::ChaCha20Poly1305;
use cipher::generic_array::GenericArray;
use cipher::{BlockEncrypt, KeyInit};
use ghash::universal_hash::UniversalHash;
use ghash::GHash;

use super::super::{read_bytes, write_bytes};
use super::{read_array, same_bytes, DONE, REFUSED};
use crate::loader::symbols::Registry;

const WRONG_CALL: i32 = 2;
const AES_GCM: u32 = 1;
const CHACHA_POLY: u32 = 2;
const BLOCK: usize = 16;
/// The nonce length whose first counter is the nonce itself.
const USUAL_NONCE: usize = 12;
/// Blocks turned into key stream at once.
const TOGETHER: usize = 8;

type Block = [u8; BLOCK];

pub(super) fn register(registry: &mut Registry) {
    registry.function("gamebridge_crypto_authenticated_cipher", cipher_call as usize);
}

// ----- AES-GCM -----

/// AES in counting mode with its proof, as NIST SP 800-38D says.
struct Counted<Cipher> {
    cipher: Cipher,
    hash_key: Block,
    first: Block,
}

impl<Cipher> Counted<Cipher>
where
    Cipher: BlockEncrypt<BlockSize = cipher::consts::U16> + KeyInit,
{
    fn new(key: &[u8], nonce: &[u8]) -> Option<Self> {
        let cipher = Cipher::new_from_slice(key).ok()?;
        let mut hash_key = GenericArray::from([0; BLOCK]);
        cipher.encrypt_block(&mut hash_key);
        let hash_key = hash_key.into();
        let first = if nonce.len() == USUAL_NONCE {
            let mut first = [0; BLOCK];
            first[..USUAL_NONCE].copy_from_slice(nonce);
            first[BLOCK - 1] = 1;
            first
        } else {
            proof(&hash_key, &[], nonce)
        };
        Some(Self {
            cipher,
            hash_key,
            first,
        })
    }

    /// Mixes the key stream into `message`, which does and undoes it.
    fn mix(&self, message: &mut [u8]) {
        let mut count = u32::from_be_bytes([self.first[12], self.first[13], self.first[14], self.first[15]]);
        for part in message.chunks_mut(BLOCK * TOGETHER) {
            let mut stream = [GenericArray::from(self.first); TOGETHER];
            for block in &mut stream {
                count = count.wrapping_add(1);
                block[12..].copy_from_slice(&count.to_be_bytes());
            }
            self.cipher.encrypt_blocks(&mut stream);
            for (byte, key) in part.iter_mut().zip(stream.iter().flatten()) {
                *byte ^= key;
            }
        }
    }

    fn tag(&self, extra: &[u8], message: &[u8]) -> Block {
        let mut last = GenericArray::from(self.first);
        self.cipher.encrypt_block(&mut last);
        let mut tag = proof(&self.hash_key, extra, message);
        tag.iter_mut().zip(last).for_each(|(byte, key)| *byte ^= key);
        tag
    }
}

/// GHASH over two texts, each filled up to whole blocks, and their lengths in bits.
fn proof(hash_key: &Block, extra: &[u8], message: &[u8]) -> Block {
    let mut hash = GHash::new(&(*hash_key).into());
    hash.update_padded(extra);
    hash.update_padded(message);
    let mut lengths = [0; BLOCK];
    lengths[..8].copy_from_slice(&(extra.len() as u64 * 8).to_be_bytes());
    lengths[8..].copy_from_slice(&(message.len() as u64 * 8).to_be_bytes());
    hash.update_padded(&lengths);
    hash.finalize().into()
}

/// Seals or opens `message` in place. None for a key or nonce of the wrong size, false for a wrong proof.
fn count<Cipher>(opening: bool, texts: [&[u8]; 3], message: &mut [u8], tag: &mut Block) -> Option<bool>
where
    Cipher: BlockEncrypt<BlockSize = cipher::consts::U16> + KeyInit,
{
    let [key, nonce, extra] = texts;
    let counted = Counted::<Cipher>::new(key, nonce).filter(|_| nonce.len() >= USUAL_NONCE)?;
    if opening {
        if !same_bytes(&counted.tag(extra, message), tag) {
            return Some(false);
        }
        counted.mix(message);
    } else {
        counted.mix(message);
        *tag = counted.tag(extra, message);
    }
    Some(true)
}

// ----- ChaCha20-Poly1305 -----

fn chacha(opening: bool, texts: [&[u8]; 3], message: &mut [u8], tag: &mut Block) -> Option<bool> {
    let [key, nonce, extra] = texts;
    let cipher = <ChaCha20Poly1305 as chacha20poly1305::KeyInit>::new_from_slice(key).ok()?;
    let nonce = <[u8; USUAL_NONCE]>::try_from(nonce).ok()?.into();
    if opening {
        let given = (*tag).into();
        return Some(
            cipher
                .decrypt_inout_detached(&nonce, extra, message.into(), &given)
                .is_ok(),
        );
    }
    *tag = cipher
        .encrypt_inout_detached(&nonce, extra, message.into())
        .ok()?
        .into();
    Some(true)
}

// ----- Entry point -----

/// Works in place on `message`; `counts` holds the lengths of the key, the nonce, the extra text and the message.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn cipher_call(
    kind: u32,
    opening: u32,
    key: *const u8,
    nonce: *const u8,
    extra: *const u8,
    message: *mut u8,
    tag: *mut u8,
    counts: *const isize,
) -> i32 {
    if counts.is_null() || tag.is_null() {
        return WRONG_CALL;
    }
    let counts = std::slice::from_raw_parts(counts, 4);
    if counts.iter().any(|&count| count < 0) {
        return WRONG_CALL;
    }
    let texts = [
        read_bytes(key, counts[0] as usize),
        read_bytes(nonce, counts[1] as usize),
        read_bytes(extra, counts[2] as usize),
    ];
    let mut nothing = [0u8; 0];
    let message = if message.is_null() || counts[3] == 0 {
        &mut nothing[..]
    } else {
        std::slice::from_raw_parts_mut(message, counts[3] as usize)
    };
    let mut proof = read_array::<BLOCK>(tag);
    let opening = opening != 0;
    let done = match (kind, texts[0].len()) {
        (AES_GCM, 16) => count::<Aes128>(opening, texts, message, &mut proof),
        (AES_GCM, 24) => count::<Aes192>(opening, texts, message, &mut proof),
        (AES_GCM, 32) => count::<Aes256>(opening, texts, message, &mut proof),
        (CHACHA_POLY, _) => chacha(opening, texts, message, &mut proof),
        _ => None,
    };
    match done {
        Some(true) => {
            write_bytes(tag, &proof);
            DONE
        }
        Some(false) => REFUSED,
        None => WRONG_CALL,
    }
}

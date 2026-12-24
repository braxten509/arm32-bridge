//! `CCHmacInit`, `CCHmacUpdate`, and `CCHmacFinal`: an HMAC fed to CommonCrypto piece by piece.
//!
//! Registered by `super::register`. Uses the block functions and starting values of `super::digest`
//! and `super::wide_digest`, `super::{read_bytes, write_bytes}`, and `crate::loader::symbols`.
//!
//! The game owns a `CCHmacContext` of 384 bytes, usually on its stack. Everything is kept inside
//! it, so a context that never reaches `CCHmacFinal` leaks nothing. `CCHmacFinal` uses the
//! context up and wipes what came from the key.
//!
//! Main parts, in order: Apple's sizes and algorithm numbers, the context's contents, `register`,
//! the three C entry points, wiping, and the per-algorithm hashing steps.

use super::digest::{
    md5, md5_block, sha1, sha1_block, sha224, sha256, sha256_block, MD5_START, SHA1_START, SHA224_START, SHA256_START,
};
use super::wide_digest::{self, sha384, sha512, SHA384_START, SHA512_START, WIDE_BLOCK_BYTES};
use super::{read_bytes, write_bytes};
use crate::loader::symbols::Registry;

/// The size of Apple's `CCHmacContext` (96 words).
const APPLE_CONTEXT_BYTES: usize = 384;
/// The block size of MD5, SHA-1, SHA-224, and SHA-256.
const NARROW_BLOCK_BYTES: usize = 64;
/// `CCHmacAlgorithm` numbers.
const ALGORITHM_SHA1: u32 = 0;
const ALGORITHM_MD5: u32 = 1;
const ALGORITHM_SHA256: u32 = 2;
const ALGORITHM_SHA384: u32 = 3;
const ALGORITHM_SHA512: u32 = 4;
const ALGORITHM_SHA224: u32 = 5;
/// What a used-up context says its algorithm is.
const ALGORITHM_SPENT: u32 = u32::MAX;
/// The bytes HMAC mixes the key with before the inner and the outer hash.
const INNER_KEY_MASK: u8 = 0x36;
const OUTER_KEY_MASK: u8 = 0x5c;
/// The byte that ends a hashed message, before the zero padding.
const PADDING_START: u8 = 0x80;

const _: () = assert!(std::mem::size_of::<Context>() <= APPLE_CONTEXT_BYTES);

/// What the game's context holds. Apple only promises it 4-byte alignment, so it is always
/// copied in and out whole.
#[repr(C)]
#[derive(Clone, Copy)]
struct Context {
    algorithm: u32,
    /// Hash states; the 32-bit hashes use one word of each entry.
    inner: [u64; 8],
    outer: [u64; 8],
    /// Message bytes taken so far (the key block not counted).
    length: u64,
    waiting: [u8; WIDE_BLOCK_BYTES],
}

#[derive(Clone, Copy)]
struct Kind {
    block_bytes: usize,
    digest_bytes: usize,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("CCHmacInit", hmac_init as usize);
    registry.function("CCHmacUpdate", hmac_update as usize);
    registry.function("CCHmacFinal", hmac_final as usize);
}

extern "C" fn hmac_init(context: *mut u8, algorithm: u32, key: *const u8, key_length: usize) {
    if context.is_null() {
        return;
    }
    let key = unsafe { read_bytes(key, key_length) };
    let mut fresh = Context {
        algorithm,
        inner: [0; 8],
        outer: [0; 8],
        length: 0,
        waiting: [0; WIDE_BLOCK_BYTES],
    };
    match kind_of(algorithm) {
        Some(kind) => {
            // A key longer than a block is hashed first; the block is padded with zeros.
            let mut block = [0u8; WIDE_BLOCK_BYTES];
            if key.len() > kind.block_bytes {
                let mut digest = hash(algorithm, key);
                block[..digest.len()].copy_from_slice(&digest);
                wipe(&mut digest);
            } else {
                block[..key.len()].copy_from_slice(key);
            }
            fresh.inner = start_state(algorithm);
            fresh.outer = fresh.inner;
            let mut inner = block.map(|byte| byte ^ INNER_KEY_MASK);
            let mut outer = block.map(|byte| byte ^ OUTER_KEY_MASK);
            compress(algorithm, &mut fresh.inner, &inner[..kind.block_bytes]);
            compress(algorithm, &mut fresh.outer, &outer[..kind.block_bytes]);
            wipe(&mut block);
            wipe(&mut inner);
            wipe(&mut outer);
        }
        None => crate::log!("CommonCrypto: CCHmacInit with unknown hash kind {algorithm}"),
    }
    store(context, fresh);
}

extern "C" fn hmac_update(context: *mut u8, data: *const u8, length: usize) {
    if context.is_null() {
        return;
    }
    let mut state = load(context);
    let Some(kind) = kind_of(state.algorithm) else {
        return;
    };
    let mut data = unsafe { read_bytes(data, length) };
    let used = (state.length % kind.block_bytes as u64) as usize;
    state.length = state.length.wrapping_add(data.len() as u64);
    if used > 0 {
        let take = data.len().min(kind.block_bytes - used);
        state.waiting[used..used + take].copy_from_slice(&data[..take]);
        data = &data[take..];
        if used + take == kind.block_bytes {
            let block = state.waiting;
            compress(state.algorithm, &mut state.inner, &block[..kind.block_bytes]);
        }
    }
    let mut blocks = data.chunks_exact(kind.block_bytes);
    for block in &mut blocks {
        compress(state.algorithm, &mut state.inner, block);
    }
    let rest = blocks.remainder();
    state.waiting[..rest.len()].copy_from_slice(rest);
    store(context, state);
}

/// Writes the finished code to `out` and uses the context up: it takes no more data.
extern "C" fn hmac_final(context: *mut u8, out: *mut u8) {
    if context.is_null() {
        return;
    }
    let state = load(context);
    let Some(kind) = kind_of(state.algorithm) else {
        return;
    };
    let block_bytes = kind.block_bytes as u64;
    let used = (state.length % block_bytes) as usize;
    let inner_digest = finish(
        state.algorithm,
        kind,
        state.inner,
        &state.waiting[..used],
        state.length.wrapping_add(block_bytes),
    );
    let digest = finish(
        state.algorithm,
        kind,
        state.outer,
        &inner_digest,
        block_bytes + kind.digest_bytes as u64,
    );
    unsafe {
        write_bytes(out, &digest);
        std::ptr::write_bytes(context, 0, std::mem::size_of::<Context>());
        (context as *mut u32).write_unaligned(ALGORITHM_SPENT);
    }
}

/// Zeroes key material in a way the compiler may not leave out.
fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
}

fn load(context: *const u8) -> Context {
    unsafe { (context as *const Context).read_unaligned() }
}

fn store(context: *mut u8, state: Context) {
    unsafe { (context as *mut Context).write_unaligned(state) };
}

fn kind_of(algorithm: u32) -> Option<Kind> {
    let (block_bytes, digest_bytes) = match algorithm {
        ALGORITHM_MD5 => (NARROW_BLOCK_BYTES, 16),
        ALGORITHM_SHA1 => (NARROW_BLOCK_BYTES, 20),
        ALGORITHM_SHA224 => (NARROW_BLOCK_BYTES, 28),
        ALGORITHM_SHA256 => (NARROW_BLOCK_BYTES, 32),
        ALGORITHM_SHA384 => (WIDE_BLOCK_BYTES, 48),
        ALGORITHM_SHA512 => (WIDE_BLOCK_BYTES, 64),
        _ => return None,
    };
    Some(Kind {
        block_bytes,
        digest_bytes,
    })
}

/// The one-shot hash, for keys longer than a block.
fn hash(algorithm: u32, data: &[u8]) -> Vec<u8> {
    match algorithm {
        ALGORITHM_MD5 => md5(data).to_vec(),
        ALGORITHM_SHA1 => sha1(data).to_vec(),
        ALGORITHM_SHA224 => sha224(data).to_vec(),
        ALGORITHM_SHA256 => sha256(data).to_vec(),
        ALGORITHM_SHA384 => sha384(data),
        _ => sha512(data),
    }
}

fn start_state(algorithm: u32) -> [u64; 8] {
    match algorithm {
        ALGORITHM_MD5 => widen(&MD5_START),
        ALGORITHM_SHA1 => widen(&SHA1_START),
        ALGORITHM_SHA224 => widen(&SHA224_START),
        ALGORITHM_SHA256 => widen(&SHA256_START),
        ALGORITHM_SHA384 => SHA384_START,
        _ => SHA512_START,
    }
}

fn compress(algorithm: u32, state: &mut [u64; 8], block: &[u8]) {
    match algorithm {
        ALGORITHM_MD5 => narrow(state, block, md5_block),
        ALGORITHM_SHA1 => narrow(state, block, sha1_block),
        ALGORITHM_SHA224 | ALGORITHM_SHA256 => narrow(state, block, sha256_block),
        _ => wide_digest::compress(state, block),
    }
}

fn widen(words: &[u32]) -> [u64; 8] {
    let mut state = [0u64; 8];
    for (slot, word) in state.iter_mut().zip(words) {
        *slot = u64::from(*word);
    }
    state
}

/// Runs a 32-bit hash's block function on the states kept in 64-bit entries.
fn narrow<const WORDS: usize>(state: &mut [u64; 8], block: &[u8], step: fn(&mut [u32; WORDS], &[u8])) {
    let mut words: [u32; WORDS] = std::array::from_fn(|i| state[i] as u32);
    step(&mut words, block);
    *state = widen(&words);
}

/// Pads the last piece of a message of `total` bytes and returns the digest.
fn finish(algorithm: u32, kind: Kind, mut state: [u64; 8], rest: &[u8], total: u64) -> Vec<u8> {
    let wide = kind.block_bytes == WIDE_BLOCK_BYTES;
    // The length field is 16 bytes for the wide hashes and 8 for the others.
    let length_bytes = kind.block_bytes / 8;
    let mut tail = rest.to_vec();
    tail.push(PADDING_START);
    while tail.len() % kind.block_bytes != kind.block_bytes - length_bytes {
        tail.push(0);
    }
    let bits = u128::from(total) * 8;
    if algorithm == ALGORITHM_MD5 {
        tail.extend_from_slice(&(bits as u64).to_le_bytes());
    } else if wide {
        tail.extend_from_slice(&bits.to_be_bytes());
    } else {
        tail.extend_from_slice(&(bits as u64).to_be_bytes());
    }
    for block in tail.chunks_exact(kind.block_bytes) {
        compress(algorithm, &mut state, block);
    }
    let mut digest: Vec<u8> = if algorithm == ALGORITHM_MD5 {
        state.iter().flat_map(|&word| (word as u32).to_le_bytes()).collect()
    } else if wide {
        state.iter().flat_map(|word| word.to_be_bytes()).collect()
    } else {
        state.iter().flat_map(|&word| (word as u32).to_be_bytes()).collect()
    };
    digest.truncate(kind.digest_bytes);
    digest
}

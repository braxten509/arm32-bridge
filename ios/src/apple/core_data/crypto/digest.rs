//! CommonCrypto's MD5 and SHA digests (one-shot and some streaming) and one-shot `CCHmac`.
//!
//! Used by `super::mod` (which re-exports `md5`, `sha1`, `sha256`), `super::derivation`,
//! `super::streaming_hmac`, and registered by `super::register`. Uses `super::wide_digest`,
//! `super::{read_bytes, write_bytes}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: initial hash-state constants, Apple-layout streaming contexts and
//! `Stream` accumulator, public one-shot hashes, `register`, block compression functions, and C
//! streaming/HMAC entry points.

use std::sync::OnceLock;

use super::wide_digest::{sha384, sha512, WIDE_BLOCK_BYTES};
use super::{read_bytes, write_bytes};
use crate::loader::symbols::Registry;

pub(super) const MD5_START: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
pub(super) const SHA1_START: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
pub(super) const SHA256_START: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
pub(super) const SHA224_START: [u32; 8] = [
    0xc1059ed8, 0x367cd507, 0x3070dd17, 0xf70e5939, 0xffc00b31, 0x68581511, 0x64f98fa7, 0xbefa4fa4,
];

/// Block size in bytes shared by MD5, SHA-1, SHA-256, and HMAC over them.
const BLOCK_BYTES: usize = 64;

// Apple `CC_MD5_CTX` (92 bytes): state A..D, bit count (low/high), 64 waiting bytes, used count.
#[repr(C)]
pub(super) struct Md5Context {
    state: [u32; 4],
    bits_low: u32,
    bits_high: u32,
    waiting: [u8; BLOCK_BYTES],
    used: u32,
}

// Apple `CC_SHA1_CTX` (96 bytes): state h0..h4, bit count (low/high), 64 waiting bytes, used count.
#[repr(C)]
pub(super) struct Sha1Context {
    state: [u32; 5],
    bits_low: u32,
    bits_high: u32,
    waiting: [u8; BLOCK_BYTES],
    used: u32,
}

// Apple `CC_SHA256_CTX` (104 bytes): bit count (low/high), 8 state words, 64 waiting bytes.
#[repr(C)]
pub(super) struct Sha256Context {
    bits_low: u32,
    bits_high: u32,
    state: [u32; 8],
    waiting: [u8; BLOCK_BYTES],
}

/// Incremental hash state borrowing a caller's Apple C context structure.
struct Stream<'a, const WORDS: usize> {
    block: fn(&mut [u32; WORDS], &[u8]),
    big_endian: bool,
    state: &'a mut [u32; WORDS],
    bits_low: &'a mut u32,
    bits_high: &'a mut u32,
    waiting: &'a mut [u8; BLOCK_BYTES],
}

impl<const WORDS: usize> Stream<'_, WORDS> {
    fn bits(&self) -> u64 {
        (u64::from(*self.bits_high) << 32) | u64::from(*self.bits_low)
    }

    /// Returns the number of buffered bytes currently waiting for a full 64-byte block.
    fn used(&self) -> usize {
        (self.bits() / 8 % BLOCK_BYTES as u64) as usize
    }

    fn update(&mut self, mut data: &[u8]) {
        let used = self.used();
        let bits = self.bits().wrapping_add((data.len() as u64).wrapping_mul(8));
        (*self.bits_low, *self.bits_high) = (bits as u32, (bits >> 32) as u32);
        if used > 0 {
            let take = data.len().min(BLOCK_BYTES - used);
            self.waiting[used..used + take].copy_from_slice(&data[..take]);
            data = &data[take..];
            if used + take < BLOCK_BYTES {
                return;
            }
            let block = *self.waiting;
            (self.block)(self.state, &block);
        }
        let mut blocks = data.chunks_exact(BLOCK_BYTES);
        for block in &mut blocks {
            (self.block)(self.state, block);
        }
        let rest = blocks.remainder();
        self.waiting[..rest.len()].copy_from_slice(rest);
    }

    /// Appends the `0x80` terminator, zero padding, and 64-bit message length.
    fn finish(&mut self) {
        let bits = self.bits();
        let used = self.used();
        let mut tail = vec![0x80u8];
        tail.resize(if used < 56 { 56 - used } else { 120 - used }, 0);
        tail.extend_from_slice(&if self.big_endian {
            bits.to_be_bytes()
        } else {
            bits.to_le_bytes()
        });
        self.update(&tail);
    }
}

/// Computes the 16-byte MD5 digest of `data`.
pub fn md5(data: &[u8]) -> [u8; 16] {
    let mut state = MD5_START;
    for block in padded(data, false).chunks(BLOCK_BYTES) {
        md5_block(&mut state, block);
    }
    words_out(&state, false)
}

/// Computes the 20-byte SHA-1 digest of `data`.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state = SHA1_START;
    for block in padded(data, true).chunks(BLOCK_BYTES) {
        sha1_block(&mut state, block);
    }
    words_out(&state, true)
}

/// SHA-256 fed piece by piece, for data too large to keep.
#[derive(Clone)]
pub struct RunningSha256 {
    state: [u32; 8],
    waiting: Vec<u8>,
    length: u64,
}

impl RunningSha256 {
    pub fn new() -> Self {
        Self {
            state: SHA256_START,
            waiting: Vec::with_capacity(BLOCK_BYTES),
            length: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.length = self.length.wrapping_add(data.len() as u64);
        if !self.waiting.is_empty() {
            let take = data.len().min(BLOCK_BYTES - self.waiting.len());
            self.waiting.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.waiting.len() < BLOCK_BYTES {
                return;
            }
            sha256_block(&mut self.state, &self.waiting);
            self.waiting.clear();
        }
        let mut blocks = data.chunks_exact(BLOCK_BYTES);
        for block in &mut blocks {
            sha256_block(&mut self.state, block);
        }
        self.waiting.extend_from_slice(blocks.remainder());
    }

    /// The digest of everything fed so far.
    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        let used = self.waiting.len();
        let mut tail = vec![0x80u8];
        tail.resize(if used < 56 { 56 - used } else { 120 - used }, 0);
        tail.extend_from_slice(&bits.to_be_bytes());
        self.update(&tail);
        words_out(&self.state, true)
    }
}

impl Default for RunningSha256 {
    fn default() -> Self {
        Self::new()
    }
}

/// Computes the 32-byte SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = SHA256_START;
    for block in padded(data, true).chunks(BLOCK_BYTES) {
        sha256_block(&mut state, block);
    }
    words_out(&state, true)
}

/// Computes the 28-byte SHA-224 digest of `data`: SHA-256 from other starting
/// values, cut short.
pub(super) fn sha224(data: &[u8]) -> [u8; 28] {
    let mut state = SHA224_START;
    for block in padded(data, true).chunks(BLOCK_BYTES) {
        sha256_block(&mut state, block);
    }
    let mut out = [0u8; 28];
    out.copy_from_slice(&words_out::<8, 32>(&state, true)[..28]);
    out
}

/// Registers `CC_MD5*`, `CC_SHA*`, and `CCHmac` symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CC_MD5", cc_md5 as usize);
    registry.function("CC_SHA1", cc_sha1 as usize);
    registry.function("CC_SHA1_Init", cc_sha1_init as usize);
    registry.function("CC_SHA1_Update", cc_sha1_update as usize);
    registry.function("CC_SHA1_Final", cc_sha1_final as usize);
    registry.function("CC_MD5_Init", cc_md5_init as usize);
    registry.function("CC_MD5_Update", cc_md5_update as usize);
    registry.function("CC_MD5_Final", cc_md5_final as usize);
    registry.function("CC_SHA256_Init", cc_sha256_init as usize);
    registry.function("CC_SHA256_Update", cc_sha256_update as usize);
    registry.function("CC_SHA256_Final", cc_sha256_final as usize);
    registry.function("CC_SHA224_Init", cc_sha224_init as usize);
    registry.function("CC_SHA224_Update", cc_sha256_update as usize);
    registry.function("CC_SHA224_Final", cc_sha224_final as usize);
    registry.function("CC_SHA256", cc_sha256 as usize);
    registry.function("CC_SHA224", cc_sha224 as usize);
    registry.function("CC_SHA384", cc_sha384 as usize);
    registry.function("CC_SHA512", cc_sha512 as usize);
    registry.function("CCHmac", cc_hmac as usize);
}

pub(super) fn hmac(hash: fn(&[u8]) -> Vec<u8>, key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac_with_block(hash, BLOCK_BYTES, key, data)
}

/// HMAC over a hash that reads `block_bytes` at a time.
pub(super) fn hmac_with_block(hash: fn(&[u8]) -> Vec<u8>, block_bytes: usize, key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut key = if key.len() > block_bytes {
        hash(key)
    } else {
        key.to_vec()
    };
    key.resize(block_bytes, 0);
    let inner: Vec<u8> = key.iter().map(|byte| byte ^ 0x36).chain(data.iter().copied()).collect();
    let mut outer: Vec<u8> = key.iter().map(|byte| byte ^ 0x5c).collect();
    outer.extend(hash(&inner));
    hash(&outer)
}

pub(super) extern "C" fn cc_md5_init(context: *mut Md5Context) -> i32 {
    unsafe {
        *context = Md5Context {
            state: MD5_START,
            bits_low: 0,
            bits_high: 0,
            waiting: [0; BLOCK_BYTES],
            used: 0,
        }
    };
    1
}

pub(super) extern "C" fn cc_md5_update(context: *mut Md5Context, data: *const u8, length: u32) -> i32 {
    let context = unsafe { &mut *context };
    md5_stream(context).update(unsafe { read_bytes(data, length as usize) });
    context.used = md5_stream(context).used() as u32;
    1
}

pub(super) extern "C" fn cc_md5_final(digest: *mut u8, context: *mut Md5Context) -> i32 {
    let state_context = unsafe { &mut *context };
    md5_stream(state_context).finish();
    let state = state_context.state;
    unsafe { hand_out_digest(digest, context, &state, false) };
    1
}

pub(super) extern "C" fn cc_sha1_init(context: *mut Sha1Context) -> i32 {
    unsafe {
        *context = Sha1Context {
            state: SHA1_START,
            bits_low: 0,
            bits_high: 0,
            waiting: [0; BLOCK_BYTES],
            used: 0,
        }
    };
    1
}

pub(super) extern "C" fn cc_sha1_update(context: *mut Sha1Context, data: *const u8, length: u32) -> i32 {
    let context = unsafe { &mut *context };
    sha1_stream(context).update(unsafe { read_bytes(data, length as usize) });
    context.used = sha1_stream(context).used() as u32;
    1
}

pub(super) extern "C" fn cc_sha1_final(digest: *mut u8, context: *mut Sha1Context) -> i32 {
    let state_context = unsafe { &mut *context };
    sha1_stream(state_context).finish();
    let state = state_context.state;
    unsafe { hand_out_digest(digest, context, &state, true) };
    1
}

pub(super) extern "C" fn cc_sha256_init(context: *mut Sha256Context) -> i32 {
    unsafe {
        *context = Sha256Context {
            bits_low: 0,
            bits_high: 0,
            state: SHA256_START,
            waiting: [0; BLOCK_BYTES],
        }
    };
    1
}

pub(super) extern "C" fn cc_sha256_update(context: *mut Sha256Context, data: *const u8, length: u32) -> i32 {
    sha256_stream(unsafe { &mut *context }).update(unsafe { read_bytes(data, length as usize) });
    1
}

pub(super) extern "C" fn cc_sha256_final(digest: *mut u8, context: *mut Sha256Context) -> i32 {
    let state_context = unsafe { &mut *context };
    sha256_stream(state_context).finish();
    let state = state_context.state;
    unsafe { hand_out_digest(digest, context, &state, true) };
    1
}

pub(super) extern "C" fn cc_sha224_init(context: *mut Sha256Context) -> i32 {
    unsafe {
        *context = Sha256Context {
            bits_low: 0,
            bits_high: 0,
            state: SHA224_START,
            waiting: [0; BLOCK_BYTES],
        }
    };
    1
}

pub(super) extern "C" fn cc_sha224_final(digest: *mut u8, context: *mut Sha256Context) -> i32 {
    let state_context = unsafe { &mut *context };
    sha256_stream(state_context).finish();
    let out: [u8; 32] = words_out(&state_context.state, true);
    unsafe {
        if !digest.is_null() {
            std::ptr::copy_nonoverlapping(out.as_ptr(), digest, 28);
        }
        std::ptr::write_bytes(context as *mut u8, 0, std::mem::size_of::<Sha256Context>());
    }
    1
}

/// Converts state words to digest bytes (little-endian for MD5, big-endian for SHA).
fn words_out<const WORDS: usize, const BYTES: usize>(state: &[u32; WORDS], big_endian: bool) -> [u8; BYTES] {
    let mut out = [0u8; BYTES];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&if big_endian {
            word.to_be_bytes()
        } else {
            word.to_le_bytes()
        });
    }
    out
}

/// Pads `data` with `0x80`, zero bytes, and its 64-bit length in the requested byte order.
fn padded(data: &[u8], big_endian: bool) -> Vec<u8> {
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % BLOCK_BYTES != 56 {
        message.push(0);
    }
    let bits = (data.len() as u64).wrapping_mul(8);
    message.extend_from_slice(&if big_endian {
        bits.to_be_bytes()
    } else {
        bits.to_le_bytes()
    });
    message
}

pub(super) fn md5_block(state: &mut [u32; 4], block: &[u8]) {
    const SHIFT: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14,
        20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6,
        10, 15, 21,
    ];
    static TABLE: OnceLock<[u32; 64]> = OnceLock::new();
    let table = TABLE.get_or_init(|| std::array::from_fn(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32));
    let words: Vec<u32> = block
        .chunks(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    let [mut first, mut second, mut third, mut fourth] = *state;
    for i in 0..64 {
        let (mixed, word_index) = match i / 16 {
            0 => ((second & third) | (!second & fourth), i),
            1 => ((fourth & second) | (!fourth & third), (5 * i + 1) % 16),
            2 => (second ^ third ^ fourth, (3 * i + 5) % 16),
            _ => (third ^ (second | !fourth), (7 * i) % 16),
        };
        let rotated = first
            .wrapping_add(mixed)
            .wrapping_add(table[i])
            .wrapping_add(words[word_index])
            .rotate_left(SHIFT[i]);
        first = fourth;
        fourth = third;
        third = second;
        second = second.wrapping_add(rotated);
    }
    for (slot, value) in state.iter_mut().zip([first, second, third, fourth]) {
        *slot = slot.wrapping_add(value);
    }
}

pub(super) fn sha1_block(state: &mut [u32; 5], block: &[u8]) {
    let mut schedule = [0u32; 80];
    for i in 0..16 {
        schedule[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
    }
    for i in 16..80 {
        schedule[i] = (schedule[i - 3] ^ schedule[i - 8] ^ schedule[i - 14] ^ schedule[i - 16]).rotate_left(1);
    }
    let [mut first, mut second, mut third, mut fourth, mut fifth] = *state;
    for (i, word) in schedule.iter().enumerate() {
        let (mixed, round_constant) = match i / 20 {
            0 => ((second & third) | (!second & fourth), 0x5A827999),
            1 => (second ^ third ^ fourth, 0x6ED9EBA1),
            2 => ((second & third) | (second & fourth) | (third & fourth), 0x8F1BBCDC),
            _ => (second ^ third ^ fourth, 0xCA62C1D6),
        };
        let next = first
            .rotate_left(5)
            .wrapping_add(mixed)
            .wrapping_add(fifth)
            .wrapping_add(round_constant)
            .wrapping_add(*word);
        fifth = fourth;
        fourth = third;
        third = second.rotate_left(30);
        second = first;
        first = next;
    }
    for (slot, value) in state.iter_mut().zip([first, second, third, fourth, fifth]) {
        *slot = slot.wrapping_add(value);
    }
}

pub(super) fn sha256_block(state: &mut [u32; 8], block: &[u8]) {
    const ROUND_CONSTANTS: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut schedule = [0u32; 64];
    for i in 0..16 {
        schedule[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
    }
    for i in 16..64 {
        let sigma_zero = schedule[i - 15].rotate_right(7) ^ schedule[i - 15].rotate_right(18) ^ (schedule[i - 15] >> 3);
        let sigma_one = schedule[i - 2].rotate_right(17) ^ schedule[i - 2].rotate_right(19) ^ (schedule[i - 2] >> 10);
        schedule[i] = schedule[i - 16]
            .wrapping_add(sigma_zero)
            .wrapping_add(schedule[i - 7])
            .wrapping_add(sigma_one);
    }
    let mut working = *state;
    for i in 0..64 {
        let upper_sigma_one = working[4].rotate_right(6) ^ working[4].rotate_right(11) ^ working[4].rotate_right(25);
        let choose = (working[4] & working[5]) ^ (!working[4] & working[6]);
        let sum_one = working[7]
            .wrapping_add(upper_sigma_one)
            .wrapping_add(choose)
            .wrapping_add(ROUND_CONSTANTS[i])
            .wrapping_add(schedule[i]);
        let upper_sigma_zero = working[0].rotate_right(2) ^ working[0].rotate_right(13) ^ working[0].rotate_right(22);
        let majority = (working[0] & working[1]) ^ (working[0] & working[2]) ^ (working[1] & working[2]);
        let sum_two = upper_sigma_zero.wrapping_add(majority);
        working = [
            sum_one.wrapping_add(sum_two),
            working[0],
            working[1],
            working[2],
            working[3].wrapping_add(sum_one),
            working[4],
            working[5],
            working[6],
        ];
    }
    for (slot, value) in state.iter_mut().zip(working) {
        *slot = slot.wrapping_add(value);
    }
}

/// Writes the completed digest to `digest` and clears the caller's context, matching Apple.
unsafe fn hand_out_digest<Context, const WORDS: usize>(
    digest: *mut u8,
    context: *mut Context,
    state: &[u32; WORDS],
    big_endian: bool,
) {
    let out: [u8; 32] = words_out(state, big_endian);
    if !digest.is_null() {
        std::ptr::copy_nonoverlapping(out.as_ptr(), digest, WORDS * 4);
    }
    std::ptr::write_bytes(context as *mut u8, 0, std::mem::size_of::<Context>());
}

fn md5_stream(context: &mut Md5Context) -> Stream<'_, 4> {
    Stream {
        block: md5_block,
        big_endian: false,
        state: &mut context.state,
        bits_low: &mut context.bits_low,
        bits_high: &mut context.bits_high,
        waiting: &mut context.waiting,
    }
}

fn sha1_stream(context: &mut Sha1Context) -> Stream<'_, 5> {
    Stream {
        block: sha1_block,
        big_endian: true,
        state: &mut context.state,
        bits_low: &mut context.bits_low,
        bits_high: &mut context.bits_high,
        waiting: &mut context.waiting,
    }
}

fn sha256_stream(context: &mut Sha256Context) -> Stream<'_, 8> {
    Stream {
        block: sha256_block,
        big_endian: true,
        state: &mut context.state,
        bits_low: &mut context.bits_low,
        bits_high: &mut context.bits_high,
        waiting: &mut context.waiting,
    }
}

/// A one-shot digest. Like Apple's, missing input of a stated length writes nothing and
/// gives NULL.
fn digest_call<Digest: AsRef<[u8]>>(data: *const u8, length: u32, out: *mut u8, hash: fn(&[u8]) -> Digest) -> *mut u8 {
    if data.is_null() && length != 0 {
        return std::ptr::null_mut();
    }
    unsafe { write_bytes(out, hash(read_bytes(data, length as usize)).as_ref()) }
}

extern "C" fn cc_md5(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, md5)
}

extern "C" fn cc_sha1(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, sha1)
}

extern "C" fn cc_sha224(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, sha224)
}

extern "C" fn cc_sha256(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, sha256)
}

extern "C" fn cc_sha384(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, sha384)
}

extern "C" fn cc_sha512(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    digest_call(data, length, out, sha512)
}

/// Computes `CCHmac(algorithm, key, key_length, data, length, out)`; like Apple, an unknown
/// hash kind writes nothing.
extern "C" fn cc_hmac(algorithm: u32, key: *const u8, key_length: usize, data: *const u8, length: usize, out: *mut u8) {
    let (key, data) = unsafe { (read_bytes(key, key_length), read_bytes(data, length)) };
    let digest = match algorithm {
        0 => hmac(|input| sha1(input).to_vec(), key, data),
        1 => hmac(|input| md5(input).to_vec(), key, data),
        2 => hmac(|input| sha256(input).to_vec(), key, data),
        3 => hmac_with_block(sha384, WIDE_BLOCK_BYTES, key, data),
        4 => hmac_with_block(sha512, WIDE_BLOCK_BYTES, key, data),
        5 => hmac(|input| sha224(input).to_vec(), key, data),
        _ => {
            crate::log!("CommonCrypto: CCHmac with unknown hash kind {algorithm}");
            return;
        }
    };
    unsafe { write_bytes(out, &digest) };
}

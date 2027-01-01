//! CommonCrypto MD2, MD4, and streaming SHA-224 digests (`CC_MD2*`, `CC_MD4*`, `CC_SHA224_*`).
//!
//! Implements RFC 1319 MD2, RFC 1320 MD4, and the streaming SHA-224 entry points using Apple's
//! exact CommonCrypto context layouts (`CC_MD2_CTX`, `CC_MD4_CTX`, and `CC_SHA256_CTX`).
//!
//! Used by `super::register` and `super::crypto_tests`. Uses `super::digest` for shared SHA-256
//! block compression and streaming helpers, `super::{read_bytes, write_bytes}`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: context structures, `register`, MD2 (RFC 1319), MD4 (RFC 1320),
//! and streaming SHA-224 entry points.

use super::digest::{padded, sha256_stream, words_out, Sha256Context, Stream, BLOCK_BYTES, MD5_START, SHA224_START};
use super::{read_bytes, write_bytes};
use crate::loader::symbols::Registry;

const MD2_BLOCK_BYTES: usize = 16;

/// RFC 1319 MD2 256-byte substitution table derived from the digits of pi.
const MD2_PI_TABLE: [u8; 256] = [
    41, 46, 67, 201, 162, 216, 124, 1, 61, 54, 84, 161, 236, 240, 6, 19, 98, 167, 5, 243, 192, 199, 115, 140, 152, 147,
    43, 217, 188, 76, 130, 202, 30, 155, 87, 60, 253, 212, 224, 22, 103, 66, 111, 24, 138, 23, 229, 18, 190, 78, 196,
    214, 218, 158, 222, 73, 160, 251, 245, 142, 187, 47, 238, 122, 169, 104, 121, 145, 21, 178, 7, 63, 148, 194, 16,
    137, 11, 34, 95, 33, 128, 127, 93, 154, 90, 144, 50, 39, 53, 62, 204, 231, 191, 247, 151, 3, 255, 25, 48, 179, 72,
    165, 181, 209, 215, 94, 146, 42, 172, 86, 170, 198, 79, 184, 56, 210, 150, 164, 125, 182, 118, 252, 107, 226, 156,
    116, 4, 241, 69, 157, 112, 89, 100, 113, 135, 32, 134, 91, 207, 101, 230, 45, 168, 2, 27, 96, 37, 173, 174, 176,
    185, 246, 28, 70, 97, 105, 52, 64, 126, 15, 85, 71, 163, 35, 221, 81, 175, 58, 195, 92, 249, 206, 186, 197, 234,
    38, 44, 83, 13, 110, 133, 40, 132, 9, 211, 223, 205, 244, 65, 129, 77, 82, 106, 220, 55, 200, 108, 193, 171, 250,
    36, 225, 123, 8, 12, 189, 177, 74, 120, 136, 149, 139, 227, 99, 232, 109, 233, 203, 213, 254, 59, 0, 29, 57, 242,
    239, 183, 14, 102, 88, 208, 228, 166, 119, 114, 248, 235, 117, 75, 10, 49, 68, 80, 180, 143, 237, 31, 26, 219, 153,
    141, 51, 159, 17, 131, 20,
];

/// Apple `CC_MD2_CTX` (148 bytes): buffered count, 16-byte block, 16-word checksum, 16-word state.
#[repr(C)]
struct Md2Context {
    used: u32,
    waiting: [u8; MD2_BLOCK_BYTES],
    checksum: [u32; MD2_BLOCK_BYTES],
    state: [u32; MD2_BLOCK_BYTES],
}

/// Apple `CC_MD4_CTX` (92 bytes): state A..D, bit count (low/high), 64 waiting bytes, used count.
#[repr(C)]
struct Md4Context {
    state: [u32; 4],
    bits_low: u32,
    bits_high: u32,
    waiting: [u8; BLOCK_BYTES],
    used: u32,
}

/// Registers `CC_MD2*`, `CC_MD4*`, and streaming `CC_SHA224_*` entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CC_MD2", cc_md2 as usize);
    registry.function("CC_MD2_Init", cc_md2_init as usize);
    registry.function("CC_MD2_Update", cc_md2_update as usize);
    registry.function("CC_MD2_Final", cc_md2_final as usize);
    registry.function("CC_MD4", cc_md4 as usize);
    registry.function("CC_MD4_Init", cc_md4_init as usize);
    registry.function("CC_MD4_Update", cc_md4_update as usize);
    registry.function("CC_MD4_Final", cc_md4_final as usize);
    registry.function("CC_SHA224_Init", cc_sha224_init as usize);
    registry.function("CC_SHA224_Update", cc_sha224_update as usize);
    registry.function("CC_SHA224_Final", cc_sha224_final as usize);
}

// ----- MD2 (RFC 1319) -----

fn md2_compress(state: &mut [u32; 16], checksum: &mut [u32; 16], block: &[u8; 16]) {
    let mut mixed = [0u8; 48];
    for index in 0..16 {
        let current = state[index] as u8;
        mixed[index] = current;
        mixed[16 + index] = block[index];
        mixed[32 + index] = current ^ block[index];
    }
    let mut carry = 0u8;
    for round in 0..18u8 {
        for slot in &mut mixed {
            *slot ^= MD2_PI_TABLE[usize::from(carry)];
            carry = *slot;
        }
        carry = carry.wrapping_add(round);
    }
    for index in 0..16 {
        state[index] = u32::from(mixed[index]);
    }
    let mut last = checksum[15] as u8;
    for index in 0..16 {
        let next = (checksum[index] as u8) ^ MD2_PI_TABLE[usize::from(block[index] ^ last)];
        checksum[index] = u32::from(next);
        last = next;
    }
}

/// Computes the 16-byte RFC 1319 MD2 digest of `data`.
pub fn md2(data: &[u8]) -> [u8; 16] {
    let mut context = Md2Context {
        used: 0,
        waiting: [0; MD2_BLOCK_BYTES],
        checksum: [0; MD2_BLOCK_BYTES],
        state: [0; MD2_BLOCK_BYTES],
    };
    md2_update(&mut context, data);
    md2_finish(&mut context)
}

fn md2_update(context: &mut Md2Context, mut data: &[u8]) {
    let used = (context.used as usize).min(MD2_BLOCK_BYTES);
    if used > 0 {
        let take = data.len().min(MD2_BLOCK_BYTES - used);
        context.waiting[used..used + take].copy_from_slice(&data[..take]);
        data = &data[take..];
        let next_used = used + take;
        if next_used < MD2_BLOCK_BYTES {
            context.used = next_used as u32;
            return;
        }
        let block = context.waiting;
        md2_compress(&mut context.state, &mut context.checksum, &block);
        context.used = 0;
    }
    let mut blocks = data.chunks_exact(MD2_BLOCK_BYTES);
    for chunk in &mut blocks {
        let mut block = [0u8; MD2_BLOCK_BYTES];
        block.copy_from_slice(chunk);
        md2_compress(&mut context.state, &mut context.checksum, &block);
    }
    let remainder = blocks.remainder();
    context.waiting[..remainder.len()].copy_from_slice(remainder);
    context.used = remainder.len() as u32;
}

fn md2_finish(context: &mut Md2Context) -> [u8; 16] {
    let used = (context.used as usize).min(MD2_BLOCK_BYTES - 1);
    let pad = (MD2_BLOCK_BYTES - used) as u8;
    context.waiting[used..].fill(pad);
    let padded_block = context.waiting;
    md2_compress(&mut context.state, &mut context.checksum, &padded_block);
    let mut checksum_block = [0u8; MD2_BLOCK_BYTES];
    for (slot, &word) in checksum_block.iter_mut().zip(&context.checksum) {
        *slot = word as u8;
    }
    md2_compress(&mut context.state, &mut context.checksum, &checksum_block);
    let mut digest = [0u8; 16];
    for (slot, &word) in digest.iter_mut().zip(&context.state) {
        *slot = word as u8;
    }
    digest
}

extern "C" fn cc_md2(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    if data.is_null() && length != 0 {
        return std::ptr::null_mut();
    }
    let digest = md2(unsafe { read_bytes(data, length as usize) });
    unsafe { write_bytes(out, &digest) }
}

extern "C" fn cc_md2_init(context: *mut Md2Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    unsafe {
        *context = Md2Context {
            used: 0,
            waiting: [0; MD2_BLOCK_BYTES],
            checksum: [0; MD2_BLOCK_BYTES],
            state: [0; MD2_BLOCK_BYTES],
        };
    }
    1
}

extern "C" fn cc_md2_update(context: *mut Md2Context, data: *const u8, length: u32) -> i32 {
    if context.is_null() {
        return 0;
    }
    md2_update(unsafe { &mut *context }, unsafe { read_bytes(data, length as usize) });
    1
}

extern "C" fn cc_md2_final(digest: *mut u8, context: *mut Md2Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    let output = md2_finish(unsafe { &mut *context });
    unsafe {
        write_bytes(digest, &output);
        std::ptr::write_bytes(context.cast::<u8>(), 0, std::mem::size_of::<Md2Context>());
    }
    1
}

// ----- MD4 (RFC 1320) -----

fn md4_block(state: &mut [u32; 4], block: &[u8]) {
    let mut words = [0u32; 16];
    for (slot, chunk) in words.iter_mut().zip(block.chunks_exact(4)) {
        *slot = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    let [mut first, mut second, mut third, mut fourth] = *state;

    const ROUND_ONE_SHIFTS: [u32; 4] = [3, 7, 11, 19];
    for index in 0..16 {
        let mixed = (second & third) | (!second & fourth);
        let next = first
            .wrapping_add(mixed)
            .wrapping_add(words[index])
            .rotate_left(ROUND_ONE_SHIFTS[index % 4]);
        first = fourth;
        fourth = third;
        third = second;
        second = next;
    }

    const ROUND_TWO_ORDER: [usize; 16] = [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15];
    const ROUND_TWO_SHIFTS: [u32; 4] = [3, 5, 9, 13];
    for (step, &word_index) in ROUND_TWO_ORDER.iter().enumerate() {
        let mixed = (second & third) | (second & fourth) | (third & fourth);
        let next = first
            .wrapping_add(mixed)
            .wrapping_add(words[word_index])
            .wrapping_add(0x5A82_7999)
            .rotate_left(ROUND_TWO_SHIFTS[step % 4]);
        first = fourth;
        fourth = third;
        third = second;
        second = next;
    }

    const ROUND_THREE_ORDER: [usize; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];
    const ROUND_THREE_SHIFTS: [u32; 4] = [3, 9, 11, 15];
    for (step, &word_index) in ROUND_THREE_ORDER.iter().enumerate() {
        let mixed = second ^ third ^ fourth;
        let next = first
            .wrapping_add(mixed)
            .wrapping_add(words[word_index])
            .wrapping_add(0x6ED9_EBA1)
            .rotate_left(ROUND_THREE_SHIFTS[step % 4]);
        first = fourth;
        fourth = third;
        third = second;
        second = next;
    }

    state[0] = state[0].wrapping_add(first);
    state[1] = state[1].wrapping_add(second);
    state[2] = state[2].wrapping_add(third);
    state[3] = state[3].wrapping_add(fourth);
}

fn md4_stream(context: &mut Md4Context) -> Stream<'_, 4> {
    Stream {
        block: md4_block,
        big_endian: false,
        state: &mut context.state,
        bits_low: &mut context.bits_low,
        bits_high: &mut context.bits_high,
        waiting: &mut context.waiting,
    }
}

/// Computes the 16-byte RFC 1320 MD4 digest of `data`.
pub fn md4(data: &[u8]) -> [u8; 16] {
    let mut state = MD5_START;
    for block in padded(data, false).chunks(BLOCK_BYTES) {
        md4_block(&mut state, block);
    }
    words_out(&state, false)
}

extern "C" fn cc_md4(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    if data.is_null() && length != 0 {
        return std::ptr::null_mut();
    }
    let digest = md4(unsafe { read_bytes(data, length as usize) });
    unsafe { write_bytes(out, &digest) }
}

extern "C" fn cc_md4_init(context: *mut Md4Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    unsafe {
        *context = Md4Context {
            state: MD5_START,
            bits_low: 0,
            bits_high: 0,
            waiting: [0; BLOCK_BYTES],
            used: 0,
        };
    }
    1
}

extern "C" fn cc_md4_update(context: *mut Md4Context, data: *const u8, length: u32) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context = unsafe { &mut *context };
    md4_stream(context).update(unsafe { read_bytes(data, length as usize) });
    context.used = md4_stream(context).used() as u32;
    1
}

extern "C" fn cc_md4_final(digest: *mut u8, context: *mut Md4Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    let state_context = unsafe { &mut *context };
    md4_stream(state_context).finish();
    let output: [u8; 16] = words_out(&state_context.state, false);
    unsafe {
        write_bytes(digest, &output);
        std::ptr::write_bytes(context.cast::<u8>(), 0, std::mem::size_of::<Md4Context>());
    }
    1
}

// ----- Streaming SHA-224 -----

extern "C" fn cc_sha224_init(context: *mut Sha256Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    unsafe {
        *context = Sha256Context {
            bits_low: 0,
            bits_high: 0,
            state: SHA224_START,
            waiting: [0; BLOCK_BYTES],
        };
    }
    1
}

extern "C" fn cc_sha224_update(context: *mut Sha256Context, data: *const u8, length: u32) -> i32 {
    if context.is_null() {
        return 0;
    }
    sha256_stream(unsafe { &mut *context }).update(unsafe { read_bytes(data, length as usize) });
    1
}

extern "C" fn cc_sha224_final(digest: *mut u8, context: *mut Sha256Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    let state_context = unsafe { &mut *context };
    sha256_stream(state_context).finish();
    let full: [u8; 32] = words_out(&state_context.state, true);
    unsafe {
        write_bytes(digest, &full[..28]);
        std::ptr::write_bytes(context.cast::<u8>(), 0, std::mem::size_of::<Sha256Context>());
    }
    1
}

//! CommonCrypto's remaining hashes and keys: SHA-384 and SHA-512 in pieces, MD2, MD4, wrapped keys.
//!
//! Used by `super::register`. Uses `super::{cipher, wide_digest, digest}`, `super::{read_bytes,
//! write_bytes, sha256}` and `crate::loader::symbols`.
//!
//! Main parts, in order: Apple's context for the wide hashes, `register`, the wide hashes, MD2 and
//! MD4, key wrapping (RFC 3394), and the measure of key derivation rounds.

use super::cipher::crypt;
use super::wide_digest::{compress, SHA384_START, SHA512_START, WIDE_BLOCK_BYTES};
use super::{read_bytes, write_bytes};
use crate::loader::symbols::Registry;

/// Apple's `CC_SHA512_CTX`: the bits so far, the hash's eight words, and waiting bytes.
#[repr(C)]
struct WideContext {
    bits: [u64; 2],
    state: [u64; 8],
    waiting: [u8; WIDE_BLOCK_BYTES],
}

const SUCCESS: i32 = 0;
const PARAMETER_ERROR: i32 = -4300;
const BUFFER_TOO_SMALL: i32 = -4301;
const DECODE_ERROR: i32 = -4304;
const AES: u32 = 0;
/// `kCCOptionECBMode`, and no filling up of the last block.
const BLOCK_BY_BLOCK: u32 = 2;
/// Wrapped keys come in pieces of this size, with one more in front.
const PIECE: usize = 8;
const WRAP_ROUNDS: u64 = 6;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "CC_SHA512_Init": start_512, "CC_SHA512_Update": update, "CC_SHA512_Final": finish_512,
        "CC_SHA384_Init": start_384, "CC_SHA384_Update": update, "CC_SHA384_Final": finish_384,
        "CC_MD2": digest_md2, "CC_MD4": digest_md4, "CCSymmetricKeyWrap": wrap_key,
        "CCSymmetricKeyUnwrap": unwrap_key, "CCSymmetricWrappedSize": wrapped_size,
        "CCSymmetricUnwrappedSize": unwrapped_size, "CCCalibratePBKDF": rounds_for_time,
    );
    registry.data(
        "CCrfc3394_iv",
        crate::loader::symbols::leak(crate::loader::symbols::leak(WRAP_START)),
    );
    registry.data("CCrfc3394_ivLen", crate::loader::symbols::leak(PIECE));
}

// ----- SHA-384 and SHA-512 in pieces -----

unsafe fn start(context: *mut WideContext, state: [u64; 8]) -> i32 {
    context.write(WideContext {
        bits: [0; 2],
        state,
        waiting: [0; WIDE_BLOCK_BYTES],
    });
    1
}

unsafe extern "C" fn start_512(context: *mut WideContext) -> i32 {
    start(context, SHA512_START)
}

unsafe extern "C" fn start_384(context: *mut WideContext) -> i32 {
    start(context, SHA384_START)
}

unsafe extern "C" fn update(context: *mut WideContext, data: *const u8, length: u32) -> i32 {
    add(&mut *context, read_bytes(data, length as usize));
    1
}

fn add(context: &mut WideContext, mut data: &[u8]) {
    let used = (context.bits[0] / 8) as usize % WIDE_BLOCK_BYTES;
    let (low, carried) = context.bits[0].overflowing_add(data.len() as u64 * 8);
    context.bits = [low, context.bits[1] + u64::from(carried)];
    if used > 0 {
        let take = data.len().min(WIDE_BLOCK_BYTES - used);
        context.waiting[used..used + take].copy_from_slice(&data[..take]);
        data = &data[take..];
        if used + take < WIDE_BLOCK_BYTES {
            return;
        }
        let block = context.waiting;
        compress(&mut context.state, &block);
    }
    let mut blocks = data.chunks_exact(WIDE_BLOCK_BYTES);
    for block in &mut blocks {
        compress(&mut context.state, block);
    }
    let rest = blocks.remainder();
    context.waiting[..rest.len()].copy_from_slice(rest);
}

unsafe fn finish(out: *mut u8, context: *mut WideContext, digest_bytes: usize) -> i32 {
    let context = &mut *context;
    let bits = u128::from(context.bits[1]) << 64 | u128::from(context.bits[0]);
    let used = (bits / 8) as usize % WIDE_BLOCK_BYTES;
    let mut tail = vec![0x80u8];
    let room = WIDE_BLOCK_BYTES - 16;
    tail.resize(
        if used < room {
            room - used
        } else {
            room + WIDE_BLOCK_BYTES - used
        },
        0,
    );
    tail.extend_from_slice(&bits.to_be_bytes());
    add(context, &tail);
    let digest: Vec<u8> = context.state.iter().flat_map(|word| word.to_be_bytes()).collect();
    write_bytes(out, &digest[..digest_bytes]);
    1
}

unsafe extern "C" fn finish_512(out: *mut u8, context: *mut WideContext) -> i32 {
    finish(out, context, 64)
}

unsafe extern "C" fn finish_384(out: *mut u8, context: *mut WideContext) -> i32 {
    finish(out, context, 48)
}

// ----- MD2 (RFC 1319) and MD4 (RFC 1320) -----

/// MD2's table: the numbers 0 to 255 shuffled by the digits of pi, as the RFC gives it.
const PI_TABLE: [u8; 256] = [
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

fn md2(data: &[u8]) -> [u8; 16] {
    let mut message = data.to_vec();
    let filling = 16 - message.len() % 16;
    message.resize(message.len() + filling, filling as u8);
    let mut sum = [0u8; 16];
    let mut last = 0;
    for block in message.chunks_exact(16) {
        for (slot, byte) in sum.iter_mut().zip(block) {
            *slot ^= PI_TABLE[usize::from(byte ^ last)];
            last = *slot;
        }
    }
    message.extend_from_slice(&sum);
    let mut state = [0u8; 48];
    for block in message.chunks_exact(16) {
        for (at, &byte) in block.iter().enumerate() {
            state[16 + at] = byte;
            state[32 + at] = byte ^ state[at];
        }
        let mut carried = 0u8;
        for round in 0..18u8 {
            for slot in &mut state {
                *slot ^= PI_TABLE[usize::from(carried)];
                carried = *slot;
            }
            carried = carried.wrapping_add(round);
        }
    }
    let mut digest = [0; 16];
    digest.copy_from_slice(&state[..16]);
    digest
}

fn md4(data: &[u8]) -> [u8; 16] {
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_le_bytes());
    let mut state = super::digest::MD5_START;
    for block in message.chunks_exact(64) {
        md4_block(&mut state, block);
    }
    let mut digest = [0; 16];
    for (bytes, word) in digest.chunks_exact_mut(4).zip(state) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    digest
}

fn md4_block(state: &mut [u32; 4], block: &[u8]) {
    let word = |at: usize| u32::from_le_bytes([block[at * 4], block[at * 4 + 1], block[at * 4 + 2], block[at * 4 + 3]]);
    /// The order each round takes the block's words in, and how far it turns each sum.
    const ORDERS: [[usize; 16]; 3] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15],
        [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15],
    ];
    const TURNS: [[u32; 4]; 3] = [[3, 7, 11, 19], [3, 5, 9, 13], [3, 9, 11, 15]];
    const ADDED: [u32; 3] = [0, 0x5a82_7999, 0x6ed9_eba1];
    let [mut a, mut b, mut c, mut d] = *state;
    for round in 0..3 {
        for (step, &at) in ORDERS[round].iter().enumerate() {
            let mixed = match round {
                0 => (b & c) | (!b & d),
                1 => (b & c) | (b & d) | (c & d),
                _ => b ^ c ^ d,
            };
            let sum = a.wrapping_add(mixed).wrapping_add(word(at)).wrapping_add(ADDED[round]);
            (a, d, c, b) = (d, c, b, sum.rotate_left(TURNS[round][step % 4]));
        }
    }
    for (slot, value) in state.iter_mut().zip([a, b, c, d]) {
        *slot = slot.wrapping_add(value);
    }
}

unsafe extern "C" fn digest_md2(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    write_bytes(out, &md2(read_bytes(data, length as usize)))
}

unsafe extern "C" fn digest_md4(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    write_bytes(out, &md4(read_bytes(data, length as usize)))
}

// ----- Wrapped keys (RFC 3394) -----

const WRAP_START: [u8; PIECE] = [0xA6; PIECE];

extern "C" fn wrapped_size(_algorithm: u32, raw_length: usize) -> usize {
    raw_length + PIECE
}

extern "C" fn unwrapped_size(_algorithm: u32, wrapped_length: usize) -> usize {
    wrapped_length.saturating_sub(PIECE)
}

/// One AES block with the wrapping key, or None for a key of the wrong size.
fn one_block(decrypt: bool, key: &[u8], block: &[u8]) -> Option<Vec<u8>> {
    crypt(decrypt, AES, BLOCK_BY_BLOCK, key, None, block)
        .ok()
        .filter(|out| out.len() == block.len())
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn wrap_key(
    _algorithm: u32,
    start: *const u8,
    start_length: usize,
    wrapping_key: *const u8,
    wrapping_key_length: usize,
    raw_key: *const u8,
    raw_key_length: usize,
    out: *mut u8,
    out_length: *mut usize,
) -> i32 {
    let raw = read_bytes(raw_key, raw_key_length);
    if start_length != PIECE || raw.len() < 2 * PIECE || raw.len() % PIECE != 0 {
        return PARAMETER_ERROR;
    }
    if *out_length < raw.len() + PIECE {
        *out_length = raw.len() + PIECE;
        return BUFFER_TOO_SMALL;
    }
    let key = read_bytes(wrapping_key, wrapping_key_length);
    let mut check = read_bytes(start, start_length).to_vec();
    let mut pieces = raw.to_vec();
    let mut step = 0u64;
    for _ in 0..WRAP_ROUNDS {
        for piece in pieces.chunks_exact_mut(PIECE) {
            step += 1;
            let Some(block) = one_block(false, key, &[&check[..], piece].concat()) else {
                return PARAMETER_ERROR;
            };
            check = block[..PIECE]
                .iter()
                .zip(step.to_be_bytes())
                .map(|(byte, count)| byte ^ count)
                .collect();
            piece.copy_from_slice(&block[PIECE..]);
        }
    }
    write_bytes(out, &[check, pieces].concat());
    *out_length = raw.len() + PIECE;
    SUCCESS
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn unwrap_key(
    _algorithm: u32,
    start: *const u8,
    start_length: usize,
    wrapping_key: *const u8,
    wrapping_key_length: usize,
    wrapped_key: *const u8,
    wrapped_key_length: usize,
    out: *mut u8,
    out_length: *mut usize,
) -> i32 {
    let wrapped = read_bytes(wrapped_key, wrapped_key_length);
    if start_length != PIECE || wrapped.len() < 3 * PIECE || wrapped.len() % PIECE != 0 {
        return PARAMETER_ERROR;
    }
    let length = wrapped.len() - PIECE;
    if *out_length < length {
        *out_length = length;
        return BUFFER_TOO_SMALL;
    }
    let key = read_bytes(wrapping_key, wrapping_key_length);
    let mut check = wrapped[..PIECE].to_vec();
    let mut pieces = wrapped[PIECE..].to_vec();
    let mut step = WRAP_ROUNDS * (length / PIECE) as u64;
    for _ in 0..WRAP_ROUNDS {
        for piece in pieces.chunks_exact_mut(PIECE).rev() {
            let counted: Vec<u8> = check
                .iter()
                .zip(step.to_be_bytes())
                .map(|(byte, count)| byte ^ count)
                .collect();
            let Some(block) = one_block(true, key, &[&counted[..], piece].concat()) else {
                return PARAMETER_ERROR;
            };
            check = block[..PIECE].to_vec();
            piece.copy_from_slice(&block[PIECE..]);
            step -= 1;
        }
    }
    if check != read_bytes(start, start_length) {
        return DECODE_ERROR;
    }
    write_bytes(out, &pieces);
    *out_length = length;
    SUCCESS
}

/// `CCCalibratePBKDF`: how many rounds take about `milliseconds`, measured with a small run.
extern "C" fn rounds_for_time(
    _algorithm: u32,
    password_length: usize,
    salt_length: usize,
    _pseudo_random: u32,
    _derived_length: usize,
    milliseconds: u32,
) -> u32 {
    const TRIAL_ROUNDS: u32 = 1000;
    let message = vec![0u8; (password_length + salt_length).min(64)];
    let before = std::time::Instant::now();
    for _ in 0..TRIAL_ROUNDS * 2 {
        std::hint::black_box(super::sha256(std::hint::black_box(&message)));
    }
    let spent = before.elapsed().as_nanos().max(1);
    let rounds = u128::from(milliseconds) * 1_000_000 * u128::from(TRIAL_ROUNDS) / spent;
    u32::try_from(rounds).unwrap_or(u32::MAX).max(1)
}

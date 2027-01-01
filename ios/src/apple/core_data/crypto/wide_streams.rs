//! CommonCrypto's remaining hashes and keys: SHA-384 and SHA-512 in pieces, MD2, MD4, wrapped keys.
//!
//! Used by `super::register`. Uses `super::{keys, wide_digest, digest}`, `super::{read_bytes,
//! write_bytes, sha256}` and `crate::loader::symbols`.
//!
//! Main parts, in order: Apple's context for the wide hashes, `register`, the wide hashes, MD2 and
//! MD4, key wrapping (RFC 3394), and the measure of key derivation rounds.

use super::keys::wrapping::{unwrapped, wrapped, Refusal, PIECE, WRAP_START};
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

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "CC_SHA512_Init": start_512, "CC_SHA512_Update": update, "CC_SHA512_Final": finish_512,
        "CC_SHA384_Init": start_384, "CC_SHA384_Update": update, "CC_SHA384_Final": finish_384,
        "CC_MD2_Init": md2_init, "CC_MD2_Update": md2_update, "CC_MD2_Final": md2_final,
        "CC_MD4_Init": md4_init, "CC_MD4_Update": md4_update, "CC_MD4_Final": md4_final,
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

/// Apple's `CC_MD2_CTX` (148 bytes): buffered count, 16-byte block, 16-word checksum, 16-word state.
#[repr(C)]
struct Md2Context {
    num: i32,
    data: [u8; 16],
    checksum: [u32; 16],
    state: [u32; 16],
}

/// Apple's `CC_MD4_CTX` (92 bytes): state A..D, bit count (low/high), 64-byte buffer, used count.
#[repr(C)]
struct Md4Context {
    state: [u32; 4],
    bits_low: u32,
    bits_high: u32,
    waiting: [u8; 64],
    used: u32,
}

fn md2_compress(context: &mut Md2Context) {
    let mut sum = [0u8; 16];
    for (slot, &word) in sum.iter_mut().zip(context.checksum.iter()) {
        *slot = word as u8;
    }
    let mut last = sum[15];
    for (slot, &byte) in sum.iter_mut().zip(context.data.iter()) {
        *slot ^= PI_TABLE[usize::from(byte ^ last)];
        last = *slot;
    }
    for (word, &byte) in context.checksum.iter_mut().zip(sum.iter()) {
        *word = u32::from(byte);
    }
    let mut work = [0u8; 48];
    for i in 0..16 {
        work[i] = context.state[i] as u8;
        work[16 + i] = context.data[i];
        work[32 + i] = work[i] ^ work[16 + i];
    }
    let mut carried = 0u8;
    for round in 0..18u8 {
        for slot in &mut work {
            *slot ^= PI_TABLE[usize::from(carried)];
            carried = *slot;
        }
        carried = carried.wrapping_add(round);
    }
    for (slot, &byte) in context.state.iter_mut().zip(work.iter()) {
        *slot = u32::from(byte);
    }
}

unsafe extern "C" fn md2_init(context: *mut Md2Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    context.write(Md2Context {
        num: 0,
        data: [0; 16],
        checksum: [0; 16],
        state: [0; 16],
    });
    1
}

unsafe extern "C" fn md2_update(context: *mut Md2Context, data: *const u8, length: u32) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context = &mut *context;
    let mut input = read_bytes(data, length as usize);
    let mut used = (context.num.max(0) as usize).min(16);
    while !input.is_empty() {
        let take = input.len().min(16 - used);
        context.data[used..used + take].copy_from_slice(&input[..take]);
        used += take;
        input = &input[take..];
        if used == 16 {
            md2_compress(context);
            used = 0;
        }
    }
    context.num = used as i32;
    1
}

unsafe extern "C" fn md2_final(out: *mut u8, context: *mut Md2Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context_ref = &mut *context;
    let used = (context_ref.num.max(0) as usize).min(15);
    let pad = (16 - used) as u8;
    for slot in &mut context_ref.data[used..16] {
        *slot = pad;
    }
    md2_compress(context_ref);
    let checksum: [u8; 16] = std::array::from_fn(|i| context_ref.checksum[i] as u8);
    context_ref.data = checksum;
    let mut work = [0u8; 48];
    for i in 0..16 {
        work[i] = context_ref.state[i] as u8;
        work[16 + i] = context_ref.data[i];
        work[32 + i] = work[i] ^ work[16 + i];
    }
    let mut carried = 0u8;
    for round in 0..18u8 {
        for slot in &mut work {
            *slot ^= PI_TABLE[usize::from(carried)];
            carried = *slot;
        }
        carried = carried.wrapping_add(round);
    }
    write_bytes(out, &work[..16]);
    std::ptr::write_bytes(context as *mut u8, 0, std::mem::size_of::<Md2Context>());
    1
}

unsafe extern "C" fn md4_init(context: *mut Md4Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    context.write(Md4Context {
        state: super::digest::MD5_START,
        bits_low: 0,
        bits_high: 0,
        waiting: [0; 64],
        used: 0,
    });
    1
}

unsafe extern "C" fn md4_update(context: *mut Md4Context, data: *const u8, length: u32) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context = &mut *context;
    let mut input = read_bytes(data, length as usize);
    let bits_before = (u64::from(context.bits_high) << 32) | u64::from(context.bits_low);
    let used = (bits_before / 8 % 64) as usize;
    let bits_after = bits_before.wrapping_add((input.len() as u64).wrapping_mul(8));
    context.bits_low = bits_after as u32;
    context.bits_high = (bits_after >> 32) as u32;
    if used > 0 {
        let take = input.len().min(64 - used);
        context.waiting[used..used + take].copy_from_slice(&input[..take]);
        input = &input[take..];
        if used + take < 64 {
            context.used = (used + take) as u32;
            return 1;
        }
        let block = context.waiting;
        md4_block(&mut context.state, &block);
    }
    let mut blocks = input.chunks_exact(64);
    for block in &mut blocks {
        md4_block(&mut context.state, block);
    }
    let rest = blocks.remainder();
    context.waiting[..rest.len()].copy_from_slice(rest);
    context.used = rest.len() as u32;
    1
}

unsafe extern "C" fn md4_final(out: *mut u8, context: *mut Md4Context) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context_ref = &mut *context;
    let bits = (u64::from(context_ref.bits_high) << 32) | u64::from(context_ref.bits_low);
    let used = (bits / 8 % 64) as usize;
    let mut tail = vec![0x80u8];
    tail.resize(if used < 56 { 56 - used } else { 120 - used }, 0);
    tail.extend_from_slice(&bits.to_le_bytes());
    md4_update(context, tail.as_ptr(), tail.len() as u32);
    let mut digest = [0u8; 16];
    for (bytes, word) in digest.chunks_exact_mut(4).zip(context_ref.state) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    write_bytes(out, &digest);
    std::ptr::write_bytes(context as *mut u8, 0, std::mem::size_of::<Md4Context>());
    1
}

unsafe extern "C" fn digest_md2(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    write_bytes(out, &md2(read_bytes(data, length as usize)))
}

unsafe extern "C" fn digest_md4(data: *const u8, length: u32, out: *mut u8) -> *mut u8 {
    write_bytes(out, &md4(read_bytes(data, length as usize)))
}

// ----- Wrapped keys (RFC 3394) -----

extern "C" fn wrapped_size(_algorithm: u32, raw_length: usize) -> usize {
    raw_length + PIECE
}

extern "C" fn unwrapped_size(_algorithm: u32, wrapped_length: usize) -> usize {
    wrapped_length.saturating_sub(PIECE)
}

/// The status of a refused key.
const fn refusal(refused: Refusal) -> i32 {
    match refused {
        Refusal::Size => PARAMETER_ERROR,
        Refusal::Changed => DECODE_ERROR,
    }
}

/// Hands out `made` when there is room for it, and says how long it is.
unsafe fn hand_out(made: Result<Vec<u8>, Refusal>, out: *mut u8, out_length: *mut usize) -> i32 {
    match made {
        Ok(made) if *out_length < made.len() => {
            *out_length = made.len();
            BUFFER_TOO_SMALL
        }
        Ok(made) => {
            write_bytes(out, &made);
            *out_length = made.len();
            SUCCESS
        }
        Err(refused) => refusal(refused),
    }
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
    let key = read_bytes(wrapping_key, wrapping_key_length);
    let made = wrapped(
        key,
        read_bytes(start, start_length),
        read_bytes(raw_key, raw_key_length),
    );
    hand_out(made, out, out_length)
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
    let key = read_bytes(wrapping_key, wrapping_key_length);
    let made = unwrapped(
        key,
        read_bytes(start, start_length),
        read_bytes(wrapped_key, wrapped_key_length),
    );
    hand_out(made, out, out_length)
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

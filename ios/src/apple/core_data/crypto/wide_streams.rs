//! CommonCrypto's remaining hashes and keys: SHA-384 and SHA-512 in pieces, wrapped keys.
//!
//! Used by `super::register`. Uses `super::{keys, wide_digest, digest}`, `super::{read_bytes,
//! write_bytes, sha256}` and `crate::loader::symbols`.
//!
//! Main parts, in order: Apple's context for the wide hashes, `register`, the wide hashes, key
//! wrapping (RFC 3394), and the measure of key derivation rounds. MD2 and MD4 are in `legacy_digests`.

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
        "CCSymmetricKeyWrap": wrap_key,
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

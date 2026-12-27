//! Keys wrapped in another key, as RFC 3394 says.
//!
//! Used by `super::register` and `crypto::wide_streams`. Uses `crypto::cipher` and `super::same_bytes`.
//!
//! Main parts, in order: `register`, `wrapped`, `unwrapped`, and CryptoKit's entry point.

use super::super::cipher::crypt;
use super::super::{read_bytes, write_bytes};
use super::{same_bytes, status};
use crate::loader::symbols::Registry;

/// Wrapped keys come in pieces of this size, with one more in front.
pub(in super::super) const PIECE: usize = 8;
pub(in super::super) const WRAP_START: [u8; PIECE] = [0xA6; PIECE];
const ROUNDS: u64 = 6;
const AES: u32 = 0;
/// `kCCOptionECBMode`, and no filling up of the last block.
const BLOCK_BY_BLOCK: u32 = 2;

/// Why a key could not be wrapped or unwrapped.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in super::super) enum Refusal {
    /// A key or text of a size that cannot be.
    Size,
    /// The first piece is another one, so the key is wrong or something was changed.
    Changed,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("gamebridge_crypto_key_wrap", wrap_call as usize);
}

/// One AES block with the wrapping key.
fn one_block(opening: bool, key: &[u8], block: &[u8]) -> Result<Vec<u8>, Refusal> {
    crypt(opening, AES, BLOCK_BY_BLOCK, key, None, block)
        .ok()
        .filter(|out| out.len() == block.len())
        .ok_or(Refusal::Size)
}

fn counted(check: &[u8], step: u64) -> Vec<u8> {
    check
        .iter()
        .zip(step.to_be_bytes())
        .map(|(byte, count)| byte ^ count)
        .collect()
}

pub(in super::super) fn wrapped(key: &[u8], start: &[u8], raw: &[u8]) -> Result<Vec<u8>, Refusal> {
    if start.len() != PIECE || raw.len() < 2 * PIECE || !raw.len().is_multiple_of(PIECE) {
        return Err(Refusal::Size);
    }
    let mut check = start.to_vec();
    let mut pieces = raw.to_vec();
    let mut step = 0;
    for _ in 0..ROUNDS {
        for piece in pieces.chunks_exact_mut(PIECE) {
            step += 1;
            let block = one_block(false, key, &[&check[..], piece].concat())?;
            check = counted(&block[..PIECE], step);
            piece.copy_from_slice(&block[PIECE..]);
        }
    }
    Ok([check, pieces].concat())
}

pub(in super::super) fn unwrapped(key: &[u8], start: &[u8], wrapped: &[u8]) -> Result<Vec<u8>, Refusal> {
    if start.len() != PIECE || wrapped.len() < 3 * PIECE || !wrapped.len().is_multiple_of(PIECE) {
        return Err(Refusal::Size);
    }
    let mut check = wrapped[..PIECE].to_vec();
    let mut pieces = wrapped[PIECE..].to_vec();
    let mut step = ROUNDS * (pieces.len() / PIECE) as u64;
    for _ in 0..ROUNDS {
        for piece in pieces.chunks_exact_mut(PIECE).rev() {
            let block = one_block(true, key, &[&counted(&check, step)[..], piece].concat())?;
            check = block[..PIECE].to_vec();
            piece.copy_from_slice(&block[PIECE..]);
            step -= 1;
        }
    }
    if same_bytes(&check, start) {
        Ok(pieces)
    } else {
        Err(Refusal::Changed)
    }
}

unsafe extern "C" fn wrap_call(
    opening: u32,
    key: *const u8,
    key_count: isize,
    input: *const u8,
    input_count: isize,
    out: *mut u8,
) -> i32 {
    let (Ok(key_count), Ok(input_count)) = (usize::try_from(key_count), usize::try_from(input_count)) else {
        return status(false);
    };
    let (key, input) = (read_bytes(key, key_count), read_bytes(input, input_count));
    let work = if opening != 0 { unwrapped } else { wrapped };
    status(work(key, &WRAP_START, input).is_ok_and(|made| !write_bytes(out, &made).is_null()))
}

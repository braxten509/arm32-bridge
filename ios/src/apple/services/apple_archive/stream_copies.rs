//! Copying one byte stream into another (`AAByteStreamProcess`, `AARandomAccessByteStreamProcess`).
//!
//! Used by `super::register`. Uses `super::byte_streams` and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, the two calls, and writing everything they read.

use super::byte_streams::{byte_stream_read, byte_stream_read_at, byte_stream_write, byte_stream_write_at, ByteStream};
use super::FLAG_PROCESS_RANDOM_ACCESS_OUTPUT;
use crate::loader::symbols::Registry;

/// Bytes moved at a time by a copy that states no size of its own.
const COPY_STEP: usize = 1 << 20;
/// The most set aside for one block, however large the app says its blocks are.
const MOST_BLOCK: usize = 1 << 24;
/// The call's answer when it fails.
const FAILED: i64 = -1;

/// Registers the two stream copying calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAByteStreamProcess", stream_process as usize);
    registry.function("AARandomAccessByteStreamProcess", random_access_process as usize);
}

/// Reads all of `source` and writes it to `target`, giving the number of bytes.
unsafe extern "C" fn stream_process(source: *mut ByteStream, target: *mut ByteStream) -> i64 {
    if source.is_null() || target.is_null() {
        return FAILED;
    }
    let mut room = vec![0u8; COPY_STEP];
    let mut total = 0i64;
    loop {
        let got = byte_stream_read(source, room.as_mut_ptr(), room.len());
        let Some(part) = usize::try_from(got).ok().and_then(|got| room.get(..got)) else {
            return FAILED;
        };
        if part.is_empty() {
            return total;
        }
        if !write_part(part, |part, _| byte_stream_write(target, part.as_ptr(), part.len())) {
            return FAILED;
        }
        total += part.len() as i64;
    }
}

/// Copies by positional reads of `block_size`, up to `most` bytes or, when that is negative, to the end.
unsafe extern "C" fn random_access_process(
    source: *mut ByteStream,
    target: *mut ByteStream,
    most: i64,
    block_size: usize,
    flags: u64,
    _threads: i32,
) -> i64 {
    if source.is_null() || target.is_null() || block_size == 0 {
        return FAILED;
    }
    let mut room = Vec::new();
    let length = block_size.min(MOST_BLOCK);
    if room.try_reserve_exact(length).is_err() {
        return FAILED;
    }
    room.resize(length, 0u8);
    let positional = flags & FLAG_PROCESS_RANDOM_ACCESS_OUTPUT != 0;
    let mut total = 0i64;
    loop {
        let wanted = match most {
            most if most < 0 => length,
            most => usize::try_from(most - total).map_or(length, |left| left.min(length)),
        };
        if wanted == 0 {
            return total;
        }
        let got = byte_stream_read_at(source, room.as_mut_ptr(), wanted, total);
        let Some(part) = usize::try_from(got).ok().and_then(|got| room.get(..got)) else {
            return FAILED;
        };
        if part.is_empty() {
            return total;
        }
        let written = write_part(part, |part, done| {
            if positional {
                byte_stream_write_at(target, part.as_ptr(), part.len(), total + done as i64)
            } else {
                byte_stream_write(target, part.as_ptr(), part.len())
            }
        });
        if !written {
            return FAILED;
        }
        total += part.len() as i64;
    }
}

/// Gives `part` to `write` until all of it is taken; `write` hears how much already is.
fn write_part(part: &[u8], mut write: impl FnMut(&[u8], usize) -> isize) -> bool {
    let mut done = 0;
    while done < part.len() {
        match usize::try_from(write(&part[done..], done)) {
            Ok(count) if count > 0 => done += count,
            _ => return false,
        }
    }
    true
}

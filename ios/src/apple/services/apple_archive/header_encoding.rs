//! The bytes of one field's value in an `AA01` header: a letter for its kind, then the value.
//!
//! Used by `super::headers`. Uses `super::headers::HeaderValue` and `super` hash constants.
//!
//! Main parts, in order: the encoder and the decoder.

use super::headers::HeaderValue;
use super::{hash_byte_length, HASH_CRC32, HASH_SHA1, HASH_SHA256, HASH_SHA384, HASH_SHA512};

/// Adds the letter of `value`'s kind and its bytes to `output`.
pub(super) fn encode_field_value(value: &HeaderValue, output: &mut Vec<u8>) {
    match value {
        HeaderValue::Flag => output.push(b'*'),
        HeaderValue::Unsigned(number) => {
            if *number <= u64::from(u8::MAX) {
                output.push(b'1');
                output.push(*number as u8);
            } else if *number <= u64::from(u16::MAX) {
                output.push(b'2');
                output.extend_from_slice(&(*number as u16).to_le_bytes());
            } else if *number <= u64::from(u32::MAX) {
                output.push(b'4');
                output.extend_from_slice(&(*number as u32).to_le_bytes());
            } else {
                output.push(b'8');
                output.extend_from_slice(&number.to_le_bytes());
            }
        }
        HeaderValue::String(bytes) => {
            let length = bytes.len().min(usize::from(u16::MAX)) as u16;
            output.push(b'P');
            output.extend_from_slice(&length.to_le_bytes());
            output.extend_from_slice(&bytes[..usize::from(length)]);
        }
        HeaderValue::Hash { function, bytes } => {
            let subtype = match *function {
                HASH_SHA1 => b'G',
                HASH_SHA256 => b'H',
                HASH_SHA384 => b'I',
                HASH_SHA512 => b'J',
                _ => b'F',
            };
            let expected = hash_byte_length(*function);
            output.push(subtype);
            for index in 0..expected {
                output.push(bytes.get(index).copied().unwrap_or(0));
            }
        }
        HeaderValue::Timespec { seconds, nanoseconds } => {
            if *nanoseconds == 0 {
                output.push(b'S');
                output.extend_from_slice(&seconds.to_le_bytes());
            } else {
                output.push(b'T');
                output.extend_from_slice(&seconds.to_le_bytes());
                output.extend_from_slice(&(*nanoseconds as i32).to_le_bytes());
            }
        }
        HeaderValue::Blob { size } => {
            if *size <= u64::from(u16::MAX) {
                output.push(b'A');
                output.extend_from_slice(&(*size as u16).to_le_bytes());
            } else if *size <= u64::from(u32::MAX) {
                output.push(b'B');
                output.extend_from_slice(&(*size as u32).to_le_bytes());
            } else {
                output.push(b'C');
                output.extend_from_slice(&size.to_le_bytes());
            }
        }
    }
}

/// The value of a field of kind `subtype`, read from `offset` and no further than `limit`.
pub(super) fn decode_field_value(subtype: u8, bytes: &[u8], offset: &mut usize, limit: usize) -> Option<HeaderValue> {
    let take = |count: usize, cursor: &mut usize| -> Option<&[u8]> {
        let end = cursor.checked_add(count)?;
        if end > limit {
            return None;
        }
        let slice = &bytes[*cursor..end];
        *cursor = end;
        Some(slice)
    };
    match subtype {
        b'*' => Some(HeaderValue::Flag),
        b'1' => Some(HeaderValue::Unsigned(u64::from(take(1, offset)?[0]))),
        b'2' => Some(HeaderValue::Unsigned(u64::from(u16::from_le_bytes(
            take(2, offset)?.try_into().ok()?,
        )))),
        b'4' => Some(HeaderValue::Unsigned(u64::from(u32::from_le_bytes(
            take(4, offset)?.try_into().ok()?,
        )))),
        b'8' => Some(HeaderValue::Unsigned(u64::from_le_bytes(
            take(8, offset)?.try_into().ok()?,
        ))),
        b'P' => {
            let length = usize::from(u16::from_le_bytes(take(2, offset)?.try_into().ok()?));
            Some(HeaderValue::String(take(length, offset)?.to_vec()))
        }
        b'F' => Some(HeaderValue::Hash {
            function: HASH_CRC32,
            bytes: take(4, offset)?.to_vec(),
        }),
        b'G' => Some(HeaderValue::Hash {
            function: HASH_SHA1,
            bytes: take(20, offset)?.to_vec(),
        }),
        b'H' => Some(HeaderValue::Hash {
            function: HASH_SHA256,
            bytes: take(32, offset)?.to_vec(),
        }),
        b'I' => Some(HeaderValue::Hash {
            function: HASH_SHA384,
            bytes: take(48, offset)?.to_vec(),
        }),
        b'J' => Some(HeaderValue::Hash {
            function: HASH_SHA512,
            bytes: take(64, offset)?.to_vec(),
        }),
        b'S' => {
            let seconds = i64::from_le_bytes(take(8, offset)?.try_into().ok()?);
            Some(HeaderValue::Timespec {
                seconds,
                nanoseconds: 0,
            })
        }
        b'T' => {
            let seconds = i64::from_le_bytes(take(8, offset)?.try_into().ok()?);
            let nanoseconds = i64::from(i32::from_le_bytes(take(4, offset)?.try_into().ok()?));
            Some(HeaderValue::Timespec { seconds, nanoseconds })
        }
        b'A' => Some(HeaderValue::Blob {
            size: u64::from(u16::from_le_bytes(take(2, offset)?.try_into().ok()?)),
        }),
        b'B' => Some(HeaderValue::Blob {
            size: u64::from(u32::from_le_bytes(take(4, offset)?.try_into().ok()?)),
        }),
        b'C' => Some(HeaderValue::Blob {
            size: u64::from_le_bytes(take(8, offset)?.try_into().ok()?),
        }),
        _ => None,
    }
}

//! Incremental streaming decode and pivot-buffered `ucnv_convertEx` engine for `unicode_converters`.
//!
//! Used by `super::unicode_converters` so `ucnv_convertEx` preserves incomplete trailing input
//! bytes and unwritten target bytes across chunked streaming calls using ICU's pivot pointers.
//! Uses `super::{text_encodings, unicode_calendar, unicode_converters}`.
//!
//! Main parts, in order: `DecodeStep` and single-character streaming decoder, pending-output
//! helpers, and `convert_stream` (`ucnv_convertEx`).

use std::ffi::{c_char, c_void};
use std::ptr;

use super::text_encodings;
use super::unicode_calendar::{set_status, status_failed, ICU_BUFFER_OVERFLOW_ERROR, ICU_ILLEGAL_ARGUMENT_ERROR};
use super::unicode_converters::{encode_utf16, Converter, EncodingKind};

const DEFAULT_PIVOT_UNITS: usize = 1024;

enum DecodeStep {
    Units([u16; 2], usize, usize),
    NeedMore,
    Empty,
}

fn consume_stream_bytes(pending: &mut Vec<u8>, input: &[u8], count: usize) -> usize {
    if count <= pending.len() {
        pending.drain(..count);
        0
    } else {
        let from_input = count - pending.len();
        pending.clear();
        from_input.min(input.len())
    }
}

fn peek_stream_byte(pending: &[u8], input: &[u8], index: usize) -> u8 {
    if index < pending.len() {
        pending[index]
    } else {
        input[index - pending.len()]
    }
}

fn utf8_prefix_valid(pending: &[u8], input: &[u8], available: usize, lead: u8) -> bool {
    if available < 2 {
        return true;
    }
    let second = peek_stream_byte(pending, input, 1);
    let second_ok = match lead {
        0xE0 => (0xA0..=0xBF).contains(&second),
        0xED => (0x80..=0x9F).contains(&second),
        0xF0 => (0x90..=0xBF).contains(&second),
        0xF4 => (0x80..=0x8F).contains(&second),
        _ => (0x80..=0xBF).contains(&second),
    };
    if !second_ok {
        return false;
    }
    (2..available).all(|index| (0x80..=0xBF).contains(&peek_stream_byte(pending, input, index)))
}

fn scalar_to_units(character: char) -> ([u16; 2], usize) {
    let mut buffer = [0u16; 2];
    let slice = character.encode_utf16(&mut buffer);
    let count = slice.len();
    (buffer, count)
}

fn decode_one_step(kind: EncodingKind, pending: &mut Vec<u8>, input: &[u8], flush: bool) -> DecodeStep {
    let total = pending.len() + input.len();
    if total == 0 {
        return DecodeStep::Empty;
    }
    match kind {
        EncodingKind::Ascii => {
            let byte = peek_stream_byte(pending, input, 0);
            let consumed = consume_stream_bytes(pending, input, 1);
            let unit = if byte < 0x80 { u16::from(byte) } else { 0xFFFD };
            DecodeStep::Units([unit, 0], 1, consumed)
        }
        EncodingKind::Latin1 => {
            let byte = peek_stream_byte(pending, input, 0);
            let consumed = consume_stream_bytes(pending, input, 1);
            DecodeStep::Units([u16::from(byte), 0], 1, consumed)
        }
        EncodingKind::Utf8 => {
            let first = peek_stream_byte(pending, input, 0);
            if first < 0x80 {
                let consumed = consume_stream_bytes(pending, input, 1);
                return DecodeStep::Units([u16::from(first), 0], 1, consumed);
            }
            let expected = match first {
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => {
                    let consumed = consume_stream_bytes(pending, input, 1);
                    return DecodeStep::Units([0xFFFD, 0], 1, consumed);
                }
            };
            if total < expected {
                if utf8_prefix_valid(pending, input, total, first) && !flush {
                    pending.extend_from_slice(input);
                    return DecodeStep::NeedMore;
                }
                let consumed = consume_stream_bytes(pending, input, 1);
                return DecodeStep::Units([0xFFFD, 0], 1, consumed);
            }
            let mut bytes = [0u8; 4];
            for (index, slot) in bytes[..expected].iter_mut().enumerate() {
                *slot = peek_stream_byte(pending, input, index);
            }
            if let Ok(text) = std::str::from_utf8(&bytes[..expected]) {
                let character = text.chars().next().unwrap_or('\u{FFFD}');
                let (units, count) = scalar_to_units(character);
                let consumed = consume_stream_bytes(pending, input, expected);
                DecodeStep::Units(units, count, consumed)
            } else {
                let consumed = consume_stream_bytes(pending, input, 1);
                DecodeStep::Units([0xFFFD, 0], 1, consumed)
            }
        }
        EncodingKind::Utf16Le | EncodingKind::Utf16Be => {
            if total < 2 {
                if !flush {
                    pending.extend_from_slice(input);
                    return DecodeStep::NeedMore;
                }
                let consumed = consume_stream_bytes(pending, input, total);
                return DecodeStep::Units([0xFFFD, 0], 1, consumed);
            }
            let pair = [peek_stream_byte(pending, input, 0), peek_stream_byte(pending, input, 1)];
            let unit = if matches!(kind, EncodingKind::Utf16Le) {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            };
            let consumed = consume_stream_bytes(pending, input, 2);
            DecodeStep::Units([unit, 0], 1, consumed)
        }
        EncodingKind::Utf32Le | EncodingKind::Utf32Be => {
            if total < 4 {
                if !flush {
                    pending.extend_from_slice(input);
                    return DecodeStep::NeedMore;
                }
                let consumed = consume_stream_bytes(pending, input, total);
                return DecodeStep::Units([0xFFFD, 0], 1, consumed);
            }
            let quad = [
                peek_stream_byte(pending, input, 0),
                peek_stream_byte(pending, input, 1),
                peek_stream_byte(pending, input, 2),
                peek_stream_byte(pending, input, 3),
            ];
            let scalar = if matches!(kind, EncodingKind::Utf32Le) {
                u32::from_le_bytes(quad)
            } else {
                u32::from_be_bytes(quad)
            };
            let (units, count) = scalar_to_units(char::from_u32(scalar).unwrap_or('\u{FFFD}'));
            let consumed = consume_stream_bytes(pending, input, 4);
            DecodeStep::Units(units, count, consumed)
        }
        EncodingKind::CoreFoundation(encoding) => {
            let mut probe = [0u8; 4];
            let max_probe = total.min(4);
            for (index, slot) in probe[..max_probe].iter_mut().enumerate() {
                *slot = peek_stream_byte(pending, input, index);
            }
            for length in 1..=max_probe {
                if let Some(units) = text_encodings::read(&probe[..length], encoding) {
                    if !units.is_empty() && !units.contains(&0xFFFD) {
                        let consumed = consume_stream_bytes(pending, input, length);
                        let second = units.get(1).copied().unwrap_or(0);
                        return DecodeStep::Units([units[0], second], units.len().min(2), consumed);
                    }
                }
            }
            if total < 4 && !flush {
                pending.extend_from_slice(input);
                return DecodeStep::NeedMore;
            }
            let consumed = consume_stream_bytes(pending, input, 1);
            DecodeStep::Units([0xFFFD, 0], 1, consumed)
        }
    }
}

unsafe fn drain_pending_out(
    target_converter: &mut Converter,
    target: &mut *mut c_char,
    target_limit: *const c_char,
) -> bool {
    if target_converter.pending_out.is_empty() {
        return true;
    }
    let available = (target_limit as usize).saturating_sub(*target as usize);
    let to_copy = target_converter.pending_out.len().min(available);
    if to_copy > 0 {
        ptr::copy_nonoverlapping(target_converter.pending_out.as_ptr(), (*target) as *mut u8, to_copy);
        *target = (*target).add(to_copy);
        target_converter.pending_out.drain(..to_copy);
    }
    target_converter.pending_out.is_empty()
}

unsafe fn emit_encoded_bytes(
    target_converter: &mut Converter,
    encoded: &[u8],
    target: &mut *mut c_char,
    target_limit: *const c_char,
) -> bool {
    let available = (target_limit as usize).saturating_sub(*target as usize);
    let to_copy = encoded.len().min(available);
    if to_copy > 0 {
        ptr::copy_nonoverlapping(encoded.as_ptr(), (*target) as *mut u8, to_copy);
        *target = (*target).add(to_copy);
    }
    if to_copy < encoded.len() {
        target_converter.pending_out.extend_from_slice(&encoded[to_copy..]);
        return false;
    }
    true
}

/// Streaming pivot-buffered `ucnv_convertEx` entry point.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe extern "C" fn ucnv_convert_ex(
    target_converter: *mut c_void,
    source_converter: *mut c_void,
    target: *mut *mut c_char,
    target_limit: *const c_char,
    source: *mut *const c_char,
    source_limit: *const c_char,
    pivot_start: *mut u16,
    pivot_source: *mut *mut u16,
    pivot_target: *mut *mut u16,
    pivot_limit: *const u16,
    reset: i8,
    flush: i8,
    status: *mut i32,
) {
    if status_failed(status) {
        return;
    }
    if target_converter.is_null()
        || source_converter.is_null()
        || target.is_null()
        || (*target).is_null()
        || target_limit.is_null()
        || source.is_null()
        || (*source).is_null()
        || source_limit.is_null()
        || (*target as usize) > (target_limit as usize)
        || (*source as usize) > (source_limit as usize)
    {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return;
    }
    let mut local_pivot = [0u16; DEFAULT_PIVOT_UNITS];
    let mut local_pivot_source = local_pivot.as_mut_ptr();
    let mut local_pivot_target = local_pivot.as_mut_ptr();
    let (pivot_begin, pivot_read, pivot_write, pivot_end) = if !pivot_start.is_null() {
        if pivot_source.is_null() || pivot_target.is_null() || pivot_limit.is_null() {
            set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
            return;
        }
        (pivot_start, pivot_source, pivot_target, pivot_limit)
    } else {
        (
            local_pivot.as_mut_ptr(),
            &raw mut local_pivot_source,
            &raw mut local_pivot_target,
            local_pivot.as_ptr().add(DEFAULT_PIVOT_UNITS),
        )
    };
    if (pivot_end as usize) <= (pivot_begin as usize) {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return;
    }
    let source_state = &mut *(source_converter as *mut Converter);
    let target_state = &mut *(target_converter as *mut Converter);
    if reset != 0 {
        source_state.pending_in.clear();
        source_state.pending_out.clear();
        source_state.pending_surrogate = None;
        target_state.pending_in.clear();
        target_state.pending_out.clear();
        target_state.pending_surrogate = None;
        *pivot_read = pivot_begin;
        *pivot_write = pivot_begin;
    }
    if (*pivot_read as usize) < (pivot_begin as usize)
        || (*pivot_write as usize) < (*pivot_read as usize)
        || (*pivot_write as usize) > (pivot_end as usize)
    {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return;
    }

    let flush_flag = flush != 0;
    let pivot_capacity = ((pivot_end as usize) - (pivot_begin as usize)) / std::mem::size_of::<u16>();

    loop {
        if !drain_pending_out(target_state, &mut *target, target_limit) {
            set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
            return;
        }
        while (*pivot_read as usize) < (*pivot_write as usize) {
            if (*target as usize) >= (target_limit as usize) {
                set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
                return;
            }
            let unit = **pivot_read;
            let encoded = if let Some(high) = target_state.pending_surrogate.take() {
                if (0xDC00..=0xDFFF).contains(&unit) {
                    *pivot_read = (*pivot_read).add(1);
                    encode_utf16(target_state.kind, &[high, unit])
                } else {
                    encode_utf16(target_state.kind, &[0xFFFD])
                }
            } else if (0xD800..=0xDBFF).contains(&unit) {
                let next_unit = (*pivot_read).add(1);
                if (next_unit as usize) < (*pivot_write as usize) {
                    let low = *next_unit;
                    if (0xDC00..=0xDFFF).contains(&low) {
                        *pivot_read = next_unit.add(1);
                        encode_utf16(target_state.kind, &[unit, low])
                    } else {
                        *pivot_read = next_unit;
                        encode_utf16(target_state.kind, &[unit])
                    }
                } else {
                    target_state.pending_surrogate = Some(unit);
                    *pivot_read = next_unit;
                    continue;
                }
            } else {
                *pivot_read = (*pivot_read).add(1);
                encode_utf16(target_state.kind, &[unit])
            };
            if !emit_encoded_bytes(target_state, &encoded, &mut *target, target_limit) {
                set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
                return;
            }
        }

        // Pivot is empty: reset both cursors and decode more source bytes.
        *pivot_read = pivot_begin;
        *pivot_write = pivot_begin;
        let min_free = if pivot_capacity >= 2 { 2 } else { 1 };
        loop {
            let free_units = ((pivot_end as usize) - (*pivot_write as usize)) / std::mem::size_of::<u16>();
            if free_units < min_free {
                break;
            }
            let remaining_len = (source_limit as usize).saturating_sub(*source as usize);
            let remaining = std::slice::from_raw_parts(*source as *const u8, remaining_len);
            match decode_one_step(source_state.kind, &mut source_state.pending_in, remaining, flush_flag) {
                DecodeStep::Units(units, count, consumed) => {
                    if count > free_units {
                        break;
                    }
                    for &unit in &units[..count] {
                        **pivot_write = unit;
                        *pivot_write = (*pivot_write).add(1);
                    }
                    *source = (*source).add(consumed);
                }
                DecodeStep::NeedMore => {
                    *source = source_limit;
                    break;
                }
                DecodeStep::Empty => break,
            }
        }

        if (*pivot_read as usize) < (*pivot_write as usize) {
            continue;
        }
        if flush_flag {
            if let Some(unpaired) = target_state.pending_surrogate.take() {
                let encoded = encode_utf16(target_state.kind, &[unpaired]);
                if !emit_encoded_bytes(target_state, &encoded, &mut *target, target_limit) {
                    set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
                    return;
                }
            }
        }
        break;
    }
}

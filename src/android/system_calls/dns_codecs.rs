//! Base64 (`__b64_ntop`, `__b64_pton`) and RFC 1876 LOC (`__loc_aton`, `__loc_ntoa`) codecs.
//!
//! Used by `super::sockets::handler` to implement the remaining BIND encoding helpers from
//! Android `<resolv.h>`. Uses `crate::engine::runtime` for guest memory and static buffers.
//!
//! Main parts, in order: constants, `handler` dispatch, RFC 4648 Base64 codecs, and RFC 1876
//! LOC record parsing and formatting.

use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret};
use crate::handler;

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const LOC_EQUATOR: u32 = 1 << 31;
const LOC_ALTITUDE_ZERO: i64 = 10_000_000;
const LOC_TEXT_CAPACITY: u32 = 128;
const LOC_DEFAULT_SIZE: u8 = 0x12;
const LOC_DEFAULT_HORIZ: u8 = 0x16;
const LOC_DEFAULT_VERT: u8 = 0x13;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__b64_ntop" => handler!(|uc, args| {
            let (source, source_length, target, target_size) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(encode_base64_guest(source, source_length, target, target_size) as u32)
        }),
        "__b64_pton" => handler!(|uc, args| {
            let (source, target, target_size) = (args.u32(), args.u32(), args.u32());
            Ret::U32(decode_base64_guest(source, target, target_size) as u32)
        }),
        "__loc_aton" => handler!(|uc, args| {
            let (ascii_address, binary_address) = (args.u32(), args.u32());
            if ascii_address == 0 || binary_address == 0 {
                return Ret::U32(0);
            }
            let text = mem().string(ascii_address);
            match parse_loc_record(&text) {
                Some(encoded) => {
                    mem().write_bytes(binary_address, &encoded);
                    Ret::U32(16)
                }
                None => Ret::U32(0),
            }
        }),
        "__loc_ntoa" => handler!(|uc, args| {
            let (binary_address, ascii_address) = (args.u32(), args.u32());
            if binary_address == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let bytes = memory.bytes(binary_address, 16);
            let Some(formatted) = format_loc_record(bytes) else {
                return Ret::U32(0);
            };
            let destination = if ascii_address != 0 {
                ascii_address
            } else {
                loc_static_buffer()
            };
            let slice = formatted.as_bytes();
            let capped = if ascii_address == 0 {
                &slice[..slice.len().min(LOC_TEXT_CAPACITY as usize - 1)]
            } else {
                slice
            };
            memory.write_bytes(destination, capped);
            memory.write_u8(destination + capped.len() as u32, 0);
            Ret::U32(destination)
        }),
        _ => None,
    }
}

fn encode_base64_guest(source: u32, source_length: u32, target: u32, target_size: u32) -> i32 {
    if target == 0 || target_size == 0 {
        return -1;
    }
    let memory = mem();
    let input = if source_length == 0 {
        &[][..]
    } else if source == 0 {
        return -1;
    } else {
        memory.bytes(source, source_length as usize)
    };
    let mut output = Vec::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let third = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (first << 16) | (second << 8) | third;
        output.push(BASE64_TABLE[((triple >> 18) & 0x3F) as usize]);
        output.push(BASE64_TABLE[((triple >> 12) & 0x3F) as usize]);
        output.push(if chunk.len() > 1 {
            BASE64_TABLE[((triple >> 6) & 0x3F) as usize]
        } else {
            b'='
        });
        output.push(if chunk.len() > 2 {
            BASE64_TABLE[(triple & 0x3F) as usize]
        } else {
            b'='
        });
    }
    if output.len() + 1 > target_size as usize {
        return -1;
    }
    memory.write_bytes(target, &output);
    memory.write_u8(target + output.len() as u32, 0);
    output.len() as i32
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn decode_base64_guest(source: u32, target: u32, target_size: u32) -> i32 {
    if source == 0 {
        return -1;
    }
    let text = mem().string(source);
    let cleaned: Vec<u8> = text.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return 0;
    }
    if !cleaned.len().is_multiple_of(4) {
        return -1;
    }
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < cleaned.len() {
        let mut group = [0u8; 4];
        let mut padding = 0usize;
        for slot in &mut group {
            let byte = cleaned[index];
            index += 1;
            if byte == b'=' {
                padding += 1;
                *slot = 0;
            } else {
                if padding > 0 {
                    return -1;
                }
                let Some(decoded) = base64_value(byte) else {
                    return -1;
                };
                *slot = decoded;
            }
        }
        if padding > 2 || (padding > 0 && index < cleaned.len()) {
            return -1;
        }
        let triple = (u32::from(group[0]) << 18)
            | (u32::from(group[1]) << 12)
            | (u32::from(group[2]) << 6)
            | u32::from(group[3]);
        output.push((triple >> 16) as u8);
        if padding < 2 {
            output.push(((triple >> 8) & 0xFF) as u8);
        } else if (triple & 0xFFFF) != 0 {
            return -1;
        }
        if padding == 0 {
            output.push((triple & 0xFF) as u8);
        } else if (triple & 0xFF) != 0 {
            return -1;
        }
    }
    if target != 0 {
        if output.len() > target_size as usize {
            return -1;
        }
        mem().write_bytes(target, &output);
    }
    output.len() as i32
}

fn encode_loc_precision(centimeters: u64) -> u8 {
    let mut scaled = centimeters;
    let mut exponent = 0u8;
    while scaled >= 10 && exponent < 9 {
        scaled = scaled.div_ceil(10);
        exponent += 1;
    }
    ((scaled.min(9) as u8) << 4) | exponent
}

fn decode_loc_precision_meters(byte: u8) -> f64 {
    let mantissa = f64::from((byte >> 4).min(9));
    let exponent = i32::from((byte & 0x0F).min(9));
    mantissa * 10f64.powi(exponent - 2)
}

fn parse_loc_angle(
    tokens: &[&str],
    index: &mut usize,
    max_degrees: i64,
    positive: &str,
    negative: &str,
) -> Option<u32> {
    let degrees: i64 = tokens.get(*index)?.parse().ok()?;
    if !(0..=max_degrees).contains(&degrees) {
        return None;
    }
    *index += 1;
    let mut minutes = 0i64;
    let mut thousandths = 0i64;
    if let Some(&next) = tokens.get(*index) {
        if !next.eq_ignore_ascii_case(positive) && !next.eq_ignore_ascii_case(negative) {
            minutes = next.parse().ok()?;
            if !(0..=59).contains(&minutes) {
                return None;
            }
            *index += 1;
            if let Some(&seconds_token) = tokens.get(*index) {
                if !seconds_token.eq_ignore_ascii_case(positive) && !seconds_token.eq_ignore_ascii_case(negative) {
                    let seconds: f64 = seconds_token.parse().ok()?;
                    if !(0.0..60.0).contains(&seconds) {
                        return None;
                    }
                    thousandths = (seconds * 1000.0).round() as i64;
                    *index += 1;
                }
            }
        }
    }
    let hemisphere = *tokens.get(*index)?;
    *index += 1;
    let total = (degrees * 3600 + minutes * 60) * 1000 + thousandths;
    if total > max_degrees * 3600 * 1000 {
        return None;
    }
    if hemisphere.eq_ignore_ascii_case(positive) {
        Some(LOC_EQUATOR.wrapping_add(total as u32))
    } else if hemisphere.eq_ignore_ascii_case(negative) {
        Some(LOC_EQUATOR.wrapping_sub(total as u32))
    } else {
        None
    }
}

fn parse_meters_to_cm(token: &str) -> Option<i64> {
    let trimmed = token
        .strip_suffix('m')
        .or_else(|| token.strip_suffix('M'))
        .unwrap_or(token);
    let meters: f64 = trimmed.parse().ok()?;
    Some((meters * 100.0).round() as i64)
}

fn parse_loc_record(text: &str) -> Option<[u8; 16]> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut index = 0usize;
    let latitude = parse_loc_angle(&tokens, &mut index, 90, "N", "S")?;
    let longitude = parse_loc_angle(&tokens, &mut index, 180, "E", "W")?;
    let altitude_cm = parse_meters_to_cm(tokens.get(index)?)?;
    index += 1;
    let encoded_altitude = (altitude_cm + LOC_ALTITUDE_ZERO).clamp(0, i64::from(u32::MAX)) as u32;
    let size = tokens
        .get(index)
        .and_then(|token| parse_meters_to_cm(token))
        .map_or(LOC_DEFAULT_SIZE, |cm| encode_loc_precision(cm.max(0) as u64));
    let horiz = tokens
        .get(index + 1)
        .and_then(|token| parse_meters_to_cm(token))
        .map_or(LOC_DEFAULT_HORIZ, |cm| encode_loc_precision(cm.max(0) as u64));
    let vert = tokens
        .get(index + 2)
        .and_then(|token| parse_meters_to_cm(token))
        .map_or(LOC_DEFAULT_VERT, |cm| encode_loc_precision(cm.max(0) as u64));

    let mut out = [0u8; 16];
    out[0] = 0;
    out[1] = size;
    out[2] = horiz;
    out[3] = vert;
    out[4..8].copy_from_slice(&latitude.to_be_bytes());
    out[8..12].copy_from_slice(&longitude.to_be_bytes());
    out[12..16].copy_from_slice(&encoded_altitude.to_be_bytes());
    Some(out)
}

fn format_loc_angle(raw: u32, positive: char, negative: char) -> String {
    let (hemi, delta) = if raw >= LOC_EQUATOR {
        (positive, raw - LOC_EQUATOR)
    } else {
        (negative, LOC_EQUATOR - raw)
    };
    let millis = delta % 1000;
    let total_seconds = delta / 1000;
    let seconds = total_seconds % 60;
    let total_minutes = total_seconds / 60;
    let minutes = total_minutes % 60;
    let degrees = total_minutes / 60;
    format!("{degrees} {minutes} {seconds}.{millis:03} {hemi}")
}

fn format_loc_record(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 16 || bytes[0] != 0 {
        return None;
    }
    let size = decode_loc_precision_meters(bytes[1]);
    let horiz = decode_loc_precision_meters(bytes[2]);
    let vert = decode_loc_precision_meters(bytes[3]);
    let latitude = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let longitude = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let altitude_raw = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    let altitude_meters = (i64::from(altitude_raw) - LOC_ALTITUDE_ZERO) as f64 / 100.0;
    Some(format!(
        "{} {} {:.2}m {:.2}m {:.2}m {:.2}m",
        format_loc_angle(latitude, 'N', 'S'),
        format_loc_angle(longitude, 'E', 'W'),
        altitude_meters,
        size,
        horiz,
        vert
    ))
}

fn loc_static_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.loc_buffer == 0 {
        let allocated = runtime.misc_alloc(LOC_TEXT_CAPACITY, 1);
        runtime.state.loc_buffer = allocated;
    }
    runtime.state.loc_buffer
}

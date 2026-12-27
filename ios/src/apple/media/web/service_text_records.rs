//! RFC 1035 / RFC 6763 DNS-SD TXT record encoding, decoding, and protocol-info conversion.
//!
//! Used by `super::network_services` to implement `CFNetServiceCreateDictionaryWithTXTData`,
//! `CFNetServiceCreateTXTDataWithDictionary`, and protocol-specific info string helpers.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared::counted`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: size constants, public `CFNetService*TXTData*` C entry points, protocol
//! string helpers, and RFC 6763 key validation and length-prefixed record parsing.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const MAX_TEXT_RECORD_ENTRY_BYTES: usize = 255;

/// Implements `CFNetServiceCreateDictionaryWithTXTData`.
pub(super) extern "C" fn create_dictionary_with_record(_allocator: usize, record_data: Id) -> Id {
    if record_data == 0 {
        return 0;
    }
    let raw = data::bytes(record_data);
    let Some(entries) = parse_entries(&raw) else {
        return 0;
    };
    let mut pairs = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        let value_data = match value {
            Some(bytes) => data::make(&bytes),
            None => data::make(&[]),
        };
        pairs.push((string::hand_out(&key), value_data));
    }
    let dictionary = collections::dictionary_from(&pairs);
    for &(_, value_data) in &pairs {
        counted::release(value_data);
    }
    dictionary
}

/// Implements `CFNetServiceCreateTXTDataWithDictionary`.
pub(super) extern "C" fn create_record_with_dictionary(_allocator: usize, key_value_pairs: Id) -> Id {
    if key_value_pairs == 0 || !collections::is_dictionary(key_value_pairs) {
        return 0;
    }
    let pairs = collections::dictionary_pairs(key_value_pairs);
    let mut encoded = Vec::new();
    for (key_object, value_object) in pairs {
        if key_object == 0 {
            return 0;
        }
        let key_text = string::get(key_object);
        if !is_valid_key(&key_text) {
            return 0;
        }
        let value_bytes = if data::is_data(value_object) {
            data::bytes(value_object)
        } else if string::is_string(value_object) {
            string::get(value_object).into_bytes()
        } else {
            return 0;
        };
        let entry_length = key_text.len() + 1 + value_bytes.len();
        if entry_length > MAX_TEXT_RECORD_ENTRY_BYTES {
            return 0;
        }
        encoded.push(entry_length as u8);
        encoded.extend_from_slice(key_text.as_bytes());
        encoded.push(b'=');
        encoded.extend_from_slice(&value_bytes);
    }
    data::make(&encoded)
}

/// Formats a raw TXT record into Apple's `\x01`-delimited legacy protocol-specific info string.
pub(super) fn format_protocol_info(record_bytes: &[u8]) -> String {
    parse_entries(record_bytes)
        .map(|entries| {
            entries
                .into_iter()
                .map(|(key, value)| match value {
                    Some(raw) => format!("{key}={}", String::from_utf8_lossy(&raw)),
                    None => key,
                })
                .collect::<Vec<_>>()
                .join("\x01")
        })
        .unwrap_or_else(|| String::from_utf8_lossy(record_bytes).into_owned())
}

/// Encodes a `\x01`-delimited legacy protocol-specific info string into length-prefixed TXT bytes.
pub(super) fn encode_protocol_info(text: &str) -> Vec<u8> {
    let mut encoded = Vec::new();
    for part in text.split('\x01').filter(|piece| !piece.is_empty()) {
        let raw = part.as_bytes();
        if raw.len() <= MAX_TEXT_RECORD_ENTRY_BYTES {
            encoded.push(raw.len() as u8);
            encoded.extend_from_slice(raw);
        }
    }
    encoded
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|byte| (0x20..=0x7e).contains(&byte) && byte != b'=')
}

fn parse_entries(bytes: &[u8]) -> Option<Vec<(String, Option<Vec<u8>>)>> {
    let mut entries: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    let mut position = 0;
    while position < bytes.len() {
        let entry_length = bytes[position] as usize;
        position += 1;
        if position + entry_length > bytes.len() {
            return None;
        }
        let slice = &bytes[position..position + entry_length];
        position += entry_length;
        if slice.is_empty() {
            continue;
        }
        let (key_bytes, value) = match slice.iter().position(|&byte| byte == b'=') {
            Some(0) => return None,
            Some(equals_index) => (&slice[..equals_index], Some(slice[equals_index + 1..].to_vec())),
            None => (slice, None),
        };
        let key = std::str::from_utf8(key_bytes).ok()?;
        if !is_valid_key(key) {
            return None;
        }
        if entries.iter().any(|(existing, _)| existing.eq_ignore_ascii_case(key)) {
            continue;
        }
        entries.push((key.to_string(), value));
    }
    Some(entries)
}

//! DNS wire-format integer helpers and domain-name compression/expansion codecs.
//!
//! Used by `super::sockets::handler`, `super::dns_symbols`, `super::dns_resolver`, and
//! `super::dns_checks`. Uses `crate::engine::runtime` to read and write guest packet buffers.
//!
//! Implements `_getshort`, `_getlong`, `__putshort`, `__putlong`, `dn_expand`, `__dn_comp`,
//! `__dn_skipname`, and `__dn_count_labels`.
//!
//! Main parts, in order: constants, `handler` dispatch, wire-name decoding/encoding helpers,
//! and compression-table matching.

use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

const MAX_DNS_NAME: usize = 255;
const MAX_LABEL_LEN: usize = 63;
const MAX_POINTER_HOPS: usize = 128;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "_getshort" => handler!(|uc, args| {
            let source = args.u32();
            let memory = mem();
            let bytes = memory.bytes(source, 2);
            Ret::U32(u32::from(u16::from_be_bytes([bytes[0], bytes[1]])))
        }),
        "_getlong" => handler!(|uc, args| {
            let source = args.u32();
            let memory = mem();
            let bytes = memory.bytes(source, 4);
            Ret::U32(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }),
        "__putshort" => handler!(|uc, args| {
            let (value, destination) = (args.u32() as u16, args.u32());
            mem().write_bytes(destination, &value.to_be_bytes());
            Ret::Void
        }),
        "__putlong" => handler!(|uc, args| {
            let (value, destination) = (args.u32(), args.u32());
            mem().write_bytes(destination, &value.to_be_bytes());
            Ret::Void
        }),
        "dn_expand" => handler!(|uc, args| {
            let (message, end_of_message, source, destination, destination_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            Ret::U32(expand_guest_name(message, end_of_message, source, destination, destination_size) as u32)
        }),
        "__dn_skipname" => handler!(|uc, args| {
            let (start, end) = (args.u32(), args.u32());
            if start == 0 || end < start {
                return Ret::U32(u32::MAX);
            }
            let length = (end - start) as usize;
            let memory = mem();
            let bytes = memory.bytes(start, length);
            Ret::U32(skip_wire_name(bytes, 0).map_or(-1i32, |consumed| consumed as i32) as u32)
        }),
        "__dn_count_labels" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            let text = mem().string(name_address);
            Ret::U32(count_domain_labels(&text) as u32)
        }),
        "__dn_comp" => handler!(|uc, args| {
            let (source, destination, length, pointers, last_pointer) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            Ret::U32(compress_guest_name(source, destination, length, pointers, last_pointer) as u32)
        }),
        _ => None,
    }
}

/// Expands a compressed DNS wire name at `start_offset` within `packet` into `(text, consumed)`.
pub(super) fn decode_wire_name(packet: &[u8], start_offset: usize) -> Option<(String, usize)> {
    if start_offset >= packet.len() {
        return None;
    }
    let mut cursor = start_offset;
    let mut consumed = 0usize;
    let mut jumped = false;
    let mut hops = 0usize;
    let mut wire_total = 0usize;
    let mut output = String::new();

    loop {
        if cursor >= packet.len() {
            return None;
        }
        let tag = packet[cursor];
        if tag == 0 {
            if !jumped {
                consumed = cursor - start_offset + 1;
            }
            break;
        }
        match tag & 0xC0 {
            0x00 => {
                let label_len = usize::from(tag);
                if label_len > MAX_LABEL_LEN || cursor + 1 + label_len > packet.len() {
                    return None;
                }
                wire_total += 1 + label_len;
                if wire_total >= MAX_DNS_NAME {
                    return None;
                }
                if !output.is_empty() {
                    output.push('.');
                }
                for &byte in &packet[cursor + 1..cursor + 1 + label_len] {
                    if matches!(byte, b'.' | b'\\' | b';' | b'(' | b')' | b'@' | b'"') {
                        output.push('\\');
                        output.push(char::from(byte));
                    } else if (0x21..=0x7E).contains(&byte) {
                        output.push(char::from(byte));
                    } else {
                        output.push_str(&format!("\\{byte:03}"));
                    }
                }
                cursor += 1 + label_len;
            }
            0xC0 => {
                if cursor + 1 >= packet.len() {
                    return None;
                }
                let target = (usize::from(tag & 0x3F) << 8) | usize::from(packet[cursor + 1]);
                if target >= packet.len() {
                    return None;
                }
                if !jumped {
                    consumed = cursor - start_offset + 2;
                    jumped = true;
                }
                hops += 1;
                if hops > MAX_POINTER_HOPS {
                    return None;
                }
                cursor = target;
            }
            _ => return None,
        }
    }
    Some((output, consumed))
}

/// Parses presentation domain name bytes into raw DNS labels (each <= 63 bytes, total wire <= 255).
/// Rejects incomplete numeric `\DDD` escapes and out-of-range byte escapes.
pub(super) fn parse_presentation_bytes(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    if bytes.is_empty() || bytes == b"." {
        return Some(Vec::new());
    }
    let mut labels: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut index = 0usize;
    let mut wire_bytes = 1usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\\' {
            index += 1;
            if index >= bytes.len() {
                return None;
            }
            if bytes[index].is_ascii_digit() {
                if index + 2 >= bytes.len() || !bytes[index + 1].is_ascii_digit() || !bytes[index + 2].is_ascii_digit()
                {
                    return None;
                }
                let parsed = u32::from(bytes[index] - b'0') * 100
                    + u32::from(bytes[index + 1] - b'0') * 10
                    + u32::from(bytes[index + 2] - b'0');
                if parsed > 255 {
                    return None;
                }
                current.push(parsed as u8);
                index += 3;
            } else {
                current.push(bytes[index]);
                index += 1;
            }
        } else if byte == b'.' {
            if current.is_empty() || current.len() > MAX_LABEL_LEN {
                return None;
            }
            wire_bytes += 1 + current.len();
            if wire_bytes > MAX_DNS_NAME {
                return None;
            }
            labels.push(std::mem::take(&mut current));
            index += 1;
            if index == bytes.len() {
                break;
            }
        } else {
            current.push(byte);
            index += 1;
        }
    }
    if !current.is_empty() {
        if current.len() > MAX_LABEL_LEN {
            return None;
        }
        wire_bytes += 1 + current.len();
        if wire_bytes > MAX_DNS_NAME {
            return None;
        }
        labels.push(current);
    }
    Some(labels)
}

/// Parses a presentation domain name into raw DNS labels (each <= 63 bytes, total wire <= 255).
pub(super) fn split_presentation_labels(name: &str) -> Option<Vec<Vec<u8>>> {
    parse_presentation_bytes(name.as_bytes())
}

/// Encodes a presentation domain name directly into uncompressed DNS wire format.
pub(super) fn encode_wire_name(name: &str) -> Option<Vec<u8>> {
    let labels = split_presentation_labels(name)?;
    let mut wire = Vec::new();
    for label in labels {
        wire.push(label.len() as u8);
        wire.extend_from_slice(&label);
    }
    wire.push(0);
    Some(wire)
}

pub(super) fn skip_wire_name(packet: &[u8], start_offset: usize) -> Option<usize> {
    let mut cursor = start_offset;
    while cursor < packet.len() {
        let tag = packet[cursor];
        if tag == 0 {
            return Some(cursor - start_offset + 1);
        }
        match tag & 0xC0 {
            0x00 => {
                let label_len = usize::from(tag);
                if label_len > MAX_LABEL_LEN || cursor + 1 + label_len > packet.len() {
                    return None;
                }
                cursor += 1 + label_len;
            }
            0xC0 => {
                if cursor + 1 >= packet.len() {
                    return None;
                }
                return Some(cursor - start_offset + 2);
            }
            _ => return None,
        }
    }
    None
}

fn expand_guest_name(message: u32, end_of_message: u32, source: u32, destination: u32, destination_size: i32) -> i32 {
    if message == 0 || source < message || end_of_message <= source || destination == 0 || destination_size <= 0 {
        return -1;
    }
    let packet_len = (end_of_message - message) as usize;
    let memory = mem();
    let packet = memory.bytes(message, packet_len);
    let Some((text, consumed)) = decode_wire_name(packet, (source - message) as usize) else {
        return -1;
    };
    let bytes = text.as_bytes();
    if bytes.len() + 1 > destination_size as usize {
        return -1;
    }
    memory.write_bytes(destination, bytes);
    memory.write_u8(destination + bytes.len() as u32, 0);
    consumed as i32
}

fn count_domain_labels(name: &str) -> usize {
    split_presentation_labels(name).map_or(0, |labels| labels.len())
}

fn wire_labels_at(packet: &[u8], start_offset: usize) -> Option<Vec<(usize, Vec<u8>)>> {
    let mut cursor = start_offset;
    let mut hops = 0usize;
    let mut result = Vec::new();
    loop {
        if cursor >= packet.len() {
            return None;
        }
        let tag = packet[cursor];
        if tag == 0 {
            break;
        }
        match tag & 0xC0 {
            0x00 => {
                let length = usize::from(tag);
                if length > MAX_LABEL_LEN || cursor + 1 + length > packet.len() {
                    return None;
                }
                result.push((cursor, packet[cursor + 1..cursor + 1 + length].to_vec()));
                cursor += 1 + length;
            }
            0xC0 => {
                if cursor + 1 >= packet.len() {
                    return None;
                }
                let target = (usize::from(tag & 0x3F) << 8) | usize::from(packet[cursor + 1]);
                hops += 1;
                if target >= packet.len() || hops > MAX_POINTER_HOPS {
                    return None;
                }
                cursor = target;
            }
            _ => return None,
        }
    }
    Some(result)
}

fn labels_match_case_insensitive(left: &[Vec<u8>], right: &[(usize, Vec<u8>)]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|(first, (_, second))| first.eq_ignore_ascii_case(second))
}

fn compress_guest_name(source: u32, destination: u32, length: i32, pointers: u32, last_pointer: u32) -> i32 {
    if source == 0 || destination == 0 || length <= 0 {
        return -1;
    }
    let name = mem().string(source);
    let Some(labels) = split_presentation_labels(&name) else {
        return -1;
    };
    let memory = mem();
    let mut compression_target: Option<(usize, u16)> = None;
    let mut next_slot_address: Option<u32> = None;

    if pointers != 0 {
        let message_base = memory.read_u32(pointers);
        if message_base != 0 && destination >= message_base {
            let mut slot = pointers + 4;
            let mut existing_names = Vec::new();
            while (last_pointer == 0 || slot < last_pointer) && (slot - pointers) < 1024 {
                let entry = memory.read_u32(slot);
                if entry == 0 {
                    if last_pointer == 0 || slot + 4 < last_pointer {
                        next_slot_address = Some(slot);
                    }
                    break;
                }
                if entry >= message_base && entry < destination {
                    existing_names.push((entry - message_base) as usize);
                }
                slot += 4;
            }
            let packet = memory.bytes(message_base, (destination - message_base) as usize);
            'outer: for suffix_start in 0..labels.len() {
                let suffix = &labels[suffix_start..];
                for &existing_offset in &existing_names {
                    let Some(candidate) = wire_labels_at(packet, existing_offset) else {
                        continue;
                    };
                    if candidate.len() >= suffix.len() {
                        let tail = &candidate[candidate.len() - suffix.len()..];
                        if labels_match_case_insensitive(suffix, tail) {
                            let target_offset = tail[0].0;
                            if target_offset < 0x4000 {
                                compression_target = Some((suffix_start, target_offset as u16));
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut encoded = Vec::new();
    let literal_count = compression_target.map_or(labels.len(), |(index, _)| index);
    for label in &labels[..literal_count] {
        encoded.push(label.len() as u8);
        encoded.extend_from_slice(label);
    }
    if let Some((_, target_offset)) = compression_target {
        encoded.push(0xC0 | ((target_offset >> 8) as u8));
        encoded.push((target_offset & 0xFF) as u8);
    } else {
        encoded.push(0);
    }
    if encoded.len() > length as usize {
        return -1;
    }
    memory.write_bytes(destination, &encoded);
    if literal_count > 0 {
        if let Some(slot) = next_slot_address {
            memory.write_u32(slot, destination);
            memory.write_u32(slot + 4, 0);
        }
    }
    encoded.len() as i32
}

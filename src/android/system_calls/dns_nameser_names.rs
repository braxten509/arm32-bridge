//! BIND 9 `<arpa/nameser.h>` DNS domain-name wire codecs and comparison handlers (`__ns_name_*`).
//!
//! Used by `super::dns_nameser` (both dispatched from `dns_nameser::handler` and sharing guest
//! memory checks, wire unpacking/formatting, canonicalization, and error helpers). Uses
//! `super::dns_packets::skip_wire_name` and `crate::engine::{memory, runtime}`.
//!
//! Implements `__ns_name_ntol`, `__ns_name_ntop`, `__ns_name_pton`, `__ns_name_unpack`,
//! `__ns_name_pack`, `__ns_name_uncompress`, `__ns_name_compress`, `__ns_name_skip`,
//! `__ns_name_rollback`, `__ns_makecanon`, and `__ns_samename`.
//!
//! Main parts, in order: protocol constants, `handler` dispatch, shared memory/wire/text helpers,
//! and name conversion/compression implementations.

use super::dns_packets::{parse_presentation_bytes, skip_wire_name};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

pub(super) const MAX_PRESENTATION_BYTES: usize = 1025;
const MAX_WIRE_NAME_BYTES: usize = 255;
const MAX_LABEL_BYTES: usize = 63;
const MAX_POINTER_HOPS: usize = 128;
const MAX_COMPRESSION_OFFSET: usize = 0x3FFF;
const MAX_POINTER_TABLE_BYTES: u32 = 1024;
const POINTER_SLOT_BYTES: u32 = 4;
const LABEL_TYPE_MASK: u8 = 0xC0;
const COMPRESSION_POINTER_TAG: u8 = 0xC0;
const COMPRESSION_OFFSET_MASK: u8 = 0x3F;
const COMPRESSION_POINTER_BYTES: usize = 2;

/// Dispatches all 11 BIND 9 `__ns_name_*`, `__ns_makecanon`, and `__ns_samename` calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__ns_name_ntol" => handler!(|uc, args| {
            let (source, destination, destination_size) = (args.u32(), args.u32(), args.u32());
            name_wire_lowercase(uc, source, destination, destination_size)
        }),
        "__ns_name_ntop" => handler!(|uc, args| {
            let (source, destination, destination_size) = (args.u32(), args.u32(), args.u32());
            name_wire_to_text(uc, source, destination, destination_size)
        }),
        "__ns_name_pton" => handler!(|uc, args| {
            let (source, destination, destination_size) = (args.u32(), args.u32(), args.u32());
            name_text_to_wire(uc, source, destination, destination_size)
        }),
        "__ns_name_unpack" => handler!(|uc, args| {
            let (message, end, source, destination, destination_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            name_unpack(uc, message, end, source, destination, destination_size)
        }),
        "__ns_name_pack" => handler!(|uc, args| {
            let (source, destination, destination_size, pointers, last_pointer) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            name_pack_wire(uc, source, destination, destination_size, pointers, last_pointer)
        }),
        "__ns_name_uncompress" => handler!(|uc, args| {
            let (message, end, source, destination, destination_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            name_uncompress(uc, message, end, source, destination, destination_size)
        }),
        "__ns_name_compress" => handler!(|uc, args| {
            let (source, destination, destination_size, pointers, last_pointer) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            name_compress_text(uc, source, destination, destination_size, pointers, last_pointer)
        }),
        "__ns_name_skip" => handler!(|uc, args| {
            let (pointer_slot, end) = (args.u32(), args.u32());
            if !range_mapped(pointer_slot, POINTER_SLOT_BYTES as usize) {
                return fail(uc, libc::EMSGSIZE);
            }
            let memory = mem();
            let start = memory.read_u32(pointer_slot);
            if start == 0 || end < start || !range_mapped(start, (end - start) as usize) {
                return fail(uc, libc::EMSGSIZE);
            }
            let slice = memory.bytes(start, (end - start) as usize);
            let Some(consumed) = skip_wire_name(slice, 0) else {
                return fail(uc, libc::EMSGSIZE);
            };
            memory.write_u32(pointer_slot, start + consumed as u32);
            Ret::U32(0)
        }),
        "__ns_name_rollback" => handler!(|uc, args| {
            let (source, pointers, last_pointer) = (args.u32(), args.u32(), args.u32());
            if pointers != 0 {
                let memory = mem();
                let mut slot = pointers;
                while (last_pointer == 0 || slot < last_pointer) && (slot - pointers) < MAX_POINTER_TABLE_BYTES {
                    if !range_mapped(slot, POINTER_SLOT_BYTES as usize) {
                        break;
                    }
                    let entry = memory.read_u32(slot);
                    if entry == 0 {
                        break;
                    }
                    if entry >= source {
                        memory.write_u32(slot, 0);
                        break;
                    }
                    slot += POINTER_SLOT_BYTES;
                }
            }
            Ret::Void
        }),
        "__ns_makecanon" => handler!(|uc, args| {
            let (source, destination, destination_size) = (args.u32(), args.u32(), args.u32());
            let Some(raw) = read_guest_text_bytes(source, MAX_PRESENTATION_BYTES) else {
                return fail(uc, libc::EMSGSIZE);
            };
            let canonical = canonicalize_bytes(&raw);
            if canonical.len() + 1 > destination_size as usize || !range_mapped(destination, canonical.len() + 1) {
                return fail(uc, libc::EMSGSIZE);
            }
            let memory = mem();
            memory.write_bytes(destination, &canonical);
            memory.write_u8(destination + canonical.len() as u32, 0);
            Ret::U32(0)
        }),
        "__ns_samename" => handler!(|uc, args| {
            let (left_address, right_address) = (args.u32(), args.u32());
            let (Some(left_raw), Some(right_raw)) = (
                read_guest_text_bytes(left_address, MAX_PRESENTATION_BYTES),
                read_guest_text_bytes(right_address, MAX_PRESENTATION_BYTES),
            ) else {
                return fail(uc, libc::EMSGSIZE);
            };
            let left = canonicalize_bytes(&left_raw);
            let right = canonicalize_bytes(&right_raw);
            if left.len() >= MAX_PRESENTATION_BYTES || right.len() >= MAX_PRESENTATION_BYTES {
                return fail(uc, libc::EMSGSIZE);
            }
            Ret::U32(u32::from(left.eq_ignore_ascii_case(&right)))
        }),
        _ => None,
    }
}

/// Checks that `[start, start + length)` is non-null, non-wrapping, and mapped in guest memory.
pub(super) fn range_mapped(start: u32, length: usize) -> bool {
    if start == 0 {
        return false;
    }
    let Some(end) = u64::from(start).checked_add(length as u64) else {
        return false;
    };
    if end > u64::from(u32::MAX) + 1 {
        return false;
    }
    layout().mapped(start, end)
}

/// Reads a NUL-terminated byte string from guest memory up to `max_bytes`, checking each byte's mapping.
pub(super) fn read_guest_text_bytes(address: u32, max_bytes: usize) -> Option<Vec<u8>> {
    if address == 0 {
        return None;
    }
    let memory = mem();
    let mut output = Vec::new();
    for offset in 0..max_bytes {
        let current = address.checked_add(offset as u32)?;
        if !range_mapped(current, 1) {
            return None;
        }
        let byte = memory.read_u8(current);
        if byte == 0 {
            return Some(output);
        }
        output.push(byte);
    }
    None
}

/// Sets guest `errno` to `error` and returns `-1` as a 32-bit guest register value.
pub(super) fn fail(uc: &Uc, error: i32) -> Ret {
    let slot = uc.get_data().errno_slot;
    mem().write_u32(slot, runtime::guest_errno(error) as u32);
    Ret::U32(u32::MAX)
}

/// Writes NUL-terminated text into `destination` and returns its byte length (with or without NUL).
pub(super) fn write_text_buffer(
    uc: &Uc,
    destination: u32,
    destination_size: u32,
    bytes: &[u8],
    include_nul: bool,
    overflow_error: i32,
) -> Ret {
    let total = bytes.len() + 1;
    if total > destination_size as usize || !range_mapped(destination, total) {
        return fail(uc, overflow_error);
    }
    let memory = mem();
    memory.write_bytes(destination, bytes);
    memory.write_u8(destination + bytes.len() as u32, 0);
    Ret::U32((bytes.len() + usize::from(include_nul)) as u32)
}

/// Unpacks a possibly compressed DNS wire name at `start_offset` into `(uncompressed_wire, consumed)`.
pub(super) fn unpack_wire_slice(packet: &[u8], start_offset: usize) -> Option<(Vec<u8>, usize)> {
    if start_offset >= packet.len() {
        return None;
    }
    let mut cursor = start_offset;
    let mut consumed = 0usize;
    let mut jumped = false;
    let mut hops = 0usize;
    let mut output = Vec::new();
    loop {
        if cursor >= packet.len() {
            return None;
        }
        let tag = packet[cursor];
        if tag == 0 {
            if output.len() >= MAX_WIRE_NAME_BYTES {
                return None;
            }
            output.push(0);
            if !jumped {
                consumed = cursor - start_offset + 1;
            }
            return Some((output, consumed));
        }
        match tag & LABEL_TYPE_MASK {
            0x00 => {
                let label_length = usize::from(tag);
                if label_length > MAX_LABEL_BYTES
                    || cursor + 1 + label_length > packet.len()
                    || output.len() + 1 + label_length >= MAX_WIRE_NAME_BYTES
                {
                    return None;
                }
                output.push(tag);
                output.extend_from_slice(&packet[cursor + 1..cursor + 1 + label_length]);
                cursor += 1 + label_length;
            }
            COMPRESSION_POINTER_TAG => {
                if cursor + 1 >= packet.len() {
                    return None;
                }
                let target = (usize::from(tag & COMPRESSION_OFFSET_MASK) << 8) | usize::from(packet[cursor + 1]);
                if target >= packet.len() {
                    return None;
                }
                if !jumped {
                    consumed = cursor - start_offset + COMPRESSION_POINTER_BYTES;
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
}

/// Formats an uncompressed DNS wire name as BIND presentation text (`"."` for the root label).
pub(super) fn wire_to_presentation(wire: &[u8]) -> Option<String> {
    if wire.is_empty() {
        return None;
    }
    if wire[0] == 0 {
        return Some(String::from("."));
    }
    let mut cursor = 0usize;
    let mut output = String::new();
    while cursor < wire.len() {
        let length = usize::from(wire[cursor]);
        if length == 0 {
            return Some(output);
        }
        if length > MAX_LABEL_BYTES || cursor + 1 + length >= wire.len() {
            return None;
        }
        if !output.is_empty() {
            output.push('.');
        }
        for &byte in &wire[cursor + 1..cursor + 1 + length] {
            if matches!(byte, b'.' | b'\\' | b';' | b'(' | b')' | b'@' | b'"' | b'$') {
                output.push('\\');
                output.push(char::from(byte));
            } else if (0x21..=0x7E).contains(&byte) {
                output.push(char::from(byte));
            } else {
                output.push_str(&format!("\\{byte:03}"));
            }
        }
        cursor += 1 + length;
    }
    None
}

/// Ensures raw presentation name bytes end with an unescaped trailing dot.
pub(super) fn canonicalize_bytes(bytes: &[u8]) -> Vec<u8> {
    if bytes.is_empty() {
        return vec![b'.'];
    }
    if ends_with_unescaped_dot(bytes) {
        bytes.to_vec()
    } else {
        let mut canonical = Vec::with_capacity(bytes.len() + 1);
        canonical.extend_from_slice(bytes);
        canonical.push(b'.');
        canonical
    }
}

fn ends_with_unescaped_dot(bytes: &[u8]) -> bool {
    if bytes.last() != Some(&b'.') {
        return false;
    }
    let backslashes = bytes[..bytes.len() - 1]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count();
    backslashes % 2 == 0
}

fn read_uncompressed_wire(source: u32) -> Option<Vec<u8>> {
    if source == 0 {
        return None;
    }
    let memory = mem();
    let mut result = Vec::new();
    let mut offset = 0u32;
    loop {
        if result.len() >= MAX_WIRE_NAME_BYTES {
            return None;
        }
        let cursor = source.checked_add(offset)?;
        if !range_mapped(cursor, 1) {
            return None;
        }
        let length_byte = memory.read_u8(cursor);
        if length_byte == 0 {
            result.push(0);
            return Some(result);
        }
        if length_byte > MAX_LABEL_BYTES as u8 {
            return None;
        }
        let label_length = usize::from(length_byte);
        if result.len() + 1 + label_length >= MAX_WIRE_NAME_BYTES {
            return None;
        }
        let label_start = cursor.checked_add(1)?;
        if !range_mapped(label_start, label_length) {
            return None;
        }
        result.push(length_byte);
        result.extend_from_slice(memory.bytes(label_start, label_length));
        offset = offset.checked_add(1 + label_length as u32)?;
    }
}

fn wire_to_labels(wire: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut cursor = 0usize;
    let mut labels = Vec::new();
    while cursor < wire.len() {
        let length = usize::from(wire[cursor]);
        if length == 0 {
            return Some(labels);
        }
        if length > MAX_LABEL_BYTES || cursor + 1 + length >= wire.len() {
            return None;
        }
        labels.push(wire[cursor + 1..cursor + 1 + length].to_vec());
        cursor += 1 + length;
    }
    None
}

fn name_wire_lowercase(uc: &Uc, source: u32, destination: u32, destination_size: u32) -> Ret {
    let Some(mut wire) = read_uncompressed_wire(source) else {
        return fail(uc, libc::EMSGSIZE);
    };
    if wire.len() > destination_size as usize || !range_mapped(destination, wire.len()) {
        return fail(uc, libc::EMSGSIZE);
    }
    let mut cursor = 0usize;
    while cursor < wire.len() {
        let length = usize::from(wire[cursor]);
        if length == 0 {
            break;
        }
        for byte in &mut wire[cursor + 1..cursor + 1 + length] {
            *byte = byte.to_ascii_lowercase();
        }
        cursor += 1 + length;
    }
    mem().write_bytes(destination, &wire);
    Ret::U32(wire.len() as u32)
}

fn name_wire_to_text(uc: &Uc, source: u32, destination: u32, destination_size: u32) -> Ret {
    let Some(wire) = read_uncompressed_wire(source) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(text) = wire_to_presentation(&wire) else {
        return fail(uc, libc::EMSGSIZE);
    };
    write_text_buffer(uc, destination, destination_size, text.as_bytes(), true, libc::EMSGSIZE)
}

fn name_text_to_wire(uc: &Uc, source: u32, destination: u32, destination_size: u32) -> Ret {
    let Some(raw) = read_guest_text_bytes(source, MAX_PRESENTATION_BYTES) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(labels) = parse_presentation_bytes(&raw) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let mut wire = Vec::new();
    for label in labels {
        wire.push(label.len() as u8);
        wire.extend_from_slice(&label);
    }
    wire.push(0);
    if wire.len() > destination_size as usize || !range_mapped(destination, wire.len()) {
        return fail(uc, libc::EMSGSIZE);
    }
    mem().write_bytes(destination, &wire);
    Ret::U32(u32::from(ends_with_unescaped_dot(&raw)))
}

fn name_unpack(uc: &Uc, message: u32, end: u32, source: u32, destination: u32, destination_size: u32) -> Ret {
    if source < message || end <= source || !range_mapped(message, (end - message) as usize) {
        return fail(uc, libc::EMSGSIZE);
    }
    let memory = mem();
    let packet = memory.bytes(message, (end - message) as usize);
    let Some((wire, consumed)) = unpack_wire_slice(packet, (source - message) as usize) else {
        return fail(uc, libc::EMSGSIZE);
    };
    if wire.len() > destination_size as usize || !range_mapped(destination, wire.len()) {
        return fail(uc, libc::EMSGSIZE);
    }
    memory.write_bytes(destination, &wire);
    Ret::U32(consumed as u32)
}

fn name_uncompress(uc: &Uc, message: u32, end: u32, source: u32, destination: u32, destination_size: u32) -> Ret {
    if source < message || end <= source || !range_mapped(message, (end - message) as usize) {
        return fail(uc, libc::EMSGSIZE);
    }
    let memory = mem();
    let packet = memory.bytes(message, (end - message) as usize);
    let Some((wire, consumed)) = unpack_wire_slice(packet, (source - message) as usize) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(text) = wire_to_presentation(&wire) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let total = text.len() + 1;
    if total > destination_size as usize || !range_mapped(destination, total) {
        return fail(uc, libc::EMSGSIZE);
    }
    memory.write_bytes(destination, text.as_bytes());
    memory.write_u8(destination + text.len() as u32, 0);
    Ret::U32(consumed as u32)
}

fn name_pack_wire(
    uc: &Uc,
    source: u32,
    destination: u32,
    destination_size: i32,
    pointers: u32,
    last_pointer: u32,
) -> Ret {
    if destination == 0 || destination_size <= 0 {
        return fail(uc, libc::EMSGSIZE);
    }
    let Some(wire) = read_uncompressed_wire(source) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(labels) = wire_to_labels(&wire) else {
        return fail(uc, libc::EMSGSIZE);
    };
    pack_labels_into_guest(
        uc,
        &labels,
        destination,
        destination_size as usize,
        pointers,
        last_pointer,
    )
}

fn name_compress_text(
    uc: &Uc,
    source: u32,
    destination: u32,
    destination_size: u32,
    pointers: u32,
    last_pointer: u32,
) -> Ret {
    if destination == 0 || destination_size == 0 {
        return fail(uc, libc::EMSGSIZE);
    }
    let Some(raw) = read_guest_text_bytes(source, MAX_PRESENTATION_BYTES) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(labels) = parse_presentation_bytes(&raw) else {
        return fail(uc, libc::EMSGSIZE);
    };
    pack_labels_into_guest(
        uc,
        &labels,
        destination,
        destination_size as usize,
        pointers,
        last_pointer,
    )
}

fn pack_labels_into_guest(
    uc: &Uc,
    labels: &[Vec<u8>],
    destination: u32,
    destination_size: usize,
    pointers: u32,
    last_pointer: u32,
) -> Ret {
    let memory = mem();
    let mut compression_target: Option<(usize, u16)> = None;
    let mut next_slot_address: Option<u32> = None;

    if pointers != 0 && range_mapped(pointers, POINTER_SLOT_BYTES as usize) {
        let message_base = memory.read_u32(pointers);
        if message_base != 0
            && destination >= message_base
            && range_mapped(message_base, (destination - message_base) as usize)
        {
            let mut slot = pointers + POINTER_SLOT_BYTES;
            let mut existing_offsets = Vec::new();
            while (last_pointer == 0 || slot < last_pointer) && (slot - pointers) < MAX_POINTER_TABLE_BYTES {
                if !range_mapped(slot, POINTER_SLOT_BYTES as usize) {
                    break;
                }
                let entry = memory.read_u32(slot);
                if entry == 0 {
                    // Only append when the caller passed a non-null `lastdnptr` with room for entry + NULL.
                    if last_pointer != 0
                        && slot.saturating_add(POINTER_SLOT_BYTES) < last_pointer
                        && range_mapped(slot, (POINTER_SLOT_BYTES * 2) as usize)
                    {
                        next_slot_address = Some(slot);
                    }
                    break;
                }
                if entry >= message_base && entry < destination {
                    existing_offsets.push((entry - message_base) as usize);
                }
                slot += POINTER_SLOT_BYTES;
            }
            let packet = memory.bytes(message_base, (destination - message_base) as usize);
            'search: for suffix_start in 0..labels.len() {
                let suffix = &labels[suffix_start..];
                for &existing in &existing_offsets {
                    let Some(candidate) = wire_labels_with_offsets(packet, existing) else {
                        continue;
                    };
                    if candidate.len() >= suffix.len() {
                        let tail = &candidate[candidate.len() - suffix.len()..];
                        let matched = suffix
                            .iter()
                            .zip(tail.iter())
                            .all(|(left, (_, right))| left.eq_ignore_ascii_case(right));
                        if matched && tail[0].0 <= MAX_COMPRESSION_OFFSET {
                            compression_target = Some((suffix_start, tail[0].0 as u16));
                            break 'search;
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
        encoded.push(COMPRESSION_POINTER_TAG | ((target_offset >> 8) as u8));
        encoded.push((target_offset & 0xFF) as u8);
    } else {
        encoded.push(0);
    }
    if encoded.len() > destination_size || !range_mapped(destination, encoded.len()) {
        return fail(uc, libc::EMSGSIZE);
    }
    memory.write_bytes(destination, &encoded);
    if literal_count > 0 {
        if let Some(slot) = next_slot_address {
            memory.write_u32(slot, destination);
            memory.write_u32(slot + POINTER_SLOT_BYTES, 0);
        }
    }
    Ret::U32(encoded.len() as u32)
}

fn wire_labels_with_offsets(packet: &[u8], start_offset: usize) -> Option<Vec<(usize, Vec<u8>)>> {
    let mut cursor = start_offset;
    let mut hops = 0usize;
    let mut labels = Vec::new();
    loop {
        if cursor >= packet.len() {
            return None;
        }
        let tag = packet[cursor];
        if tag == 0 {
            return Some(labels);
        }
        match tag & LABEL_TYPE_MASK {
            0x00 => {
                let length = usize::from(tag);
                if length > MAX_LABEL_BYTES || cursor + 1 + length > packet.len() {
                    return None;
                }
                labels.push((cursor, packet[cursor + 1..cursor + 1 + length].to_vec()));
                cursor += 1 + length;
            }
            COMPRESSION_POINTER_TAG => {
                if cursor + 1 >= packet.len() {
                    return None;
                }
                let target = (usize::from(tag & COMPRESSION_OFFSET_MASK) << 8) | usize::from(packet[cursor + 1]);
                hops += 1;
                if target >= packet.len() || hops > MAX_POINTER_HOPS {
                    return None;
                }
                cursor = target;
            }
            _ => return None,
        }
    }
}

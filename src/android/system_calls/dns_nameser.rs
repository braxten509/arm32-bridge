//! BIND 9 `<arpa/nameser.h>` DNS wire-packet header and record parser (`__ns_*`).
//!
//! Used by `super::sockets::handler` to dispatch the 22 Android API 22 `__ns_*` symbols,
//! delegating domain-name codecs to `super::dns_nameser_names` and presentation formatting to
//! `super::dns_nameser_format`. Uses `super::dns_packets::skip_wire_name` and `crate::engine::runtime`.
//!
//! Matches ARM32 bionic struct layouts verified against NDK API 28: `ns_msg` is 48 bytes (passed
//! by value in `__ns_msg_getflag` across 12 words before `flag`) and `ns_rr` is 1044 bytes with
//! `name[1025]`, `type@1026`, `rr_class@1028`, `ttl@1032`, `rdlength@1036`, and `rdata@1040`.
//!
//! Main parts, in order: layout constants, `handler` dispatch, flag extraction, and message/RR
//! parsing helpers (`init_parse`, `skip_records`, `parse_record`).

use super::dns_nameser_format;
use super::dns_nameser_names::{
    self, fail, range_mapped, unpack_wire_slice, wire_to_presentation, MAX_PRESENTATION_BYTES,
};
use super::dns_packets::skip_wire_name;
use crate::engine::runtime::{mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

const DNS_HEADER_BYTES: usize = 12;
const DNS_QUESTION_TAIL_BYTES: usize = 4;
const DNS_RECORD_HEADER_BYTES: usize = 10;
const DNS_RECORD_TTL_RDLENGTH_BYTES: usize = 6;
const SECTION_COUNT: usize = 4;
const MESSAGE_WORDS: usize = 12;
const MESSAGE_STRUCT_BYTES: usize = 48;
const RECORD_STRUCT_BYTES: usize = 1044;

const MESSAGE_OFFSET_END: u32 = 4;
const MESSAGE_OFFSET_ID: u32 = 8;
const MESSAGE_OFFSET_FLAGS: u32 = 10;
const MESSAGE_OFFSET_COUNTS: u32 = 12;
const MESSAGE_OFFSET_SECTIONS: u32 = 20;
const MESSAGE_OFFSET_SECTION: u32 = 36;
const MESSAGE_OFFSET_RECORD_INDEX: u32 = 40;
const MESSAGE_OFFSET_CURSOR: u32 = 44;

const RECORD_OFFSET_TYPE: u32 = 1026;
const RECORD_OFFSET_CLASS: u32 = 1028;
const RECORD_OFFSET_TTL: u32 = 1032;
const RECORD_OFFSET_RDLENGTH: u32 = 1036;
const RECORD_OFFSET_RDATA: u32 = 1040;

/// Dispatches all 22 BIND 9 `<arpa/nameser.h>` `__ns_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__ns_get16" => handler!(|uc, args| {
            let source = args.u32();
            if !range_mapped(source, 2) {
                return Ret::U32(0);
            }
            let memory = mem();
            let bytes = memory.bytes(source, 2);
            Ret::U32(u32::from(u16::from_be_bytes([bytes[0], bytes[1]])))
        }),
        "__ns_get32" => handler!(|uc, args| {
            let source = args.u32();
            if !range_mapped(source, 4) {
                return Ret::U32(0);
            }
            let memory = mem();
            let bytes = memory.bytes(source, 4);
            Ret::U32(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }),
        "__ns_put16" => handler!(|uc, args| {
            let (value, destination) = (args.u32() as u16, args.u32());
            if range_mapped(destination, 2) {
                mem().write_bytes(destination, &value.to_be_bytes());
            }
            Ret::Void
        }),
        "__ns_put32" => handler!(|uc, args| {
            let (value, destination) = (args.u32(), args.u32());
            if range_mapped(destination, 4) {
                mem().write_bytes(destination, &value.to_be_bytes());
            }
            Ret::Void
        }),
        "__ns_msg_getflag" => handler!(|uc, args| {
            // `ns_msg` (48 bytes = 12 words) is passed by value; word 2 holds `_id` (low) and `_flags` (high).
            let mut flags = 0u16;
            for word_index in 0..MESSAGE_WORDS {
                let word = args.u32();
                if word_index == 2 {
                    flags = (word >> 16) as u16;
                }
            }
            let flag = args.i32();
            Ret::U32(u32::from(extract_message_flag(flags, flag)))
        }),
        "__ns_initparse" => handler!(|uc, args| {
            let (message, message_length, handle) = (args.u32(), args.i32(), args.u32());
            init_parse(uc, message, message_length, handle)
        }),
        "__ns_skiprr" => handler!(|uc, args| {
            let (start, end, section, count) = (args.u32(), args.u32(), args.i32(), args.i32());
            skip_records(uc, start, end, section, count)
        }),
        "__ns_parserr" => handler!(|uc, args| {
            let (handle, section, record_index, record_out) = (args.u32(), args.i32(), args.i32(), args.u32());
            parse_record(uc, handle, section, record_index, record_out)
        }),
        _ => dns_nameser_format::handler(name).or_else(|| dns_nameser_names::handler(name)),
    }
}

fn extract_message_flag(flags: u16, flag: i32) -> u16 {
    match flag {
        0 => (flags >> 15) & 0x1,
        1 => (flags >> 11) & 0xF,
        2 => (flags >> 10) & 0x1,
        3 => (flags >> 9) & 0x1,
        4 => (flags >> 8) & 0x1,
        5 => (flags >> 7) & 0x1,
        6 => (flags >> 6) & 0x1,
        7 => (flags >> 5) & 0x1,
        8 => (flags >> 4) & 0x1,
        9 => flags & 0xF,
        _ => 0,
    }
}

fn skip_section_in_slice(packet: &[u8], start_offset: usize, section: i32, count: i32) -> Option<usize> {
    if count <= 0 {
        return Some(0);
    }
    let mut cursor = start_offset;
    for _ in 0..count {
        let name_bytes = skip_wire_name(packet, cursor)?;
        cursor += name_bytes;
        if section == 0 {
            if cursor + DNS_QUESTION_TAIL_BYTES > packet.len() {
                return None;
            }
            cursor += DNS_QUESTION_TAIL_BYTES;
        } else {
            if cursor + DNS_RECORD_HEADER_BYTES > packet.len() {
                return None;
            }
            let rdata_length = usize::from(u16::from_be_bytes([packet[cursor + 8], packet[cursor + 9]]));
            cursor += DNS_RECORD_HEADER_BYTES;
            if cursor + rdata_length > packet.len() {
                return None;
            }
            cursor += rdata_length;
        }
    }
    Some(cursor - start_offset)
}

fn init_parse(uc: &Uc, message: u32, message_length: i32, handle: u32) -> Ret {
    if message_length < DNS_HEADER_BYTES as i32
        || !range_mapped(message, message_length as usize)
        || !range_mapped(handle, MESSAGE_STRUCT_BYTES)
    {
        return fail(uc, libc::EMSGSIZE);
    }
    let end = message + message_length as u32;
    let memory = mem();
    let packet = memory.bytes(message, message_length as usize);
    let id = u16::from_be_bytes([packet[0], packet[1]]);
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    let counts = [
        u16::from_be_bytes([packet[4], packet[5]]),
        u16::from_be_bytes([packet[6], packet[7]]),
        u16::from_be_bytes([packet[8], packet[9]]),
        u16::from_be_bytes([packet[10], packet[11]]),
    ];
    let mut sections = [0u32; SECTION_COUNT];
    let mut cursor = DNS_HEADER_BYTES;
    for section in 0..SECTION_COUNT {
        let count = counts[section];
        if count == 0 {
            sections[section] = 0;
        } else {
            sections[section] = message + cursor as u32;
            let Some(skipped) = skip_section_in_slice(packet, cursor, section as i32, i32::from(count)) else {
                return fail(uc, libc::EMSGSIZE);
            };
            cursor += skipped;
        }
    }
    if cursor != packet.len() {
        return fail(uc, libc::EMSGSIZE);
    }
    memory.write_u32(handle, message);
    memory.write_u32(handle + MESSAGE_OFFSET_END, end);
    memory.write_u16(handle + MESSAGE_OFFSET_ID, id);
    memory.write_u16(handle + MESSAGE_OFFSET_FLAGS, flags);
    for (index, &count) in counts.iter().enumerate() {
        memory.write_u16(handle + MESSAGE_OFFSET_COUNTS + index as u32 * 2, count);
    }
    for (index, &section_address) in sections.iter().enumerate() {
        memory.write_u32(handle + MESSAGE_OFFSET_SECTIONS + index as u32 * 4, section_address);
    }
    memory.write_u32(handle + MESSAGE_OFFSET_SECTION, SECTION_COUNT as u32);
    memory.write_u32(handle + MESSAGE_OFFSET_RECORD_INDEX, (-1i32) as u32);
    memory.write_u32(handle + MESSAGE_OFFSET_CURSOR, 0);
    Ret::U32(0)
}

fn skip_records(uc: &Uc, start: u32, end: u32, section: i32, count: i32) -> Ret {
    if end < start || !range_mapped(start, (end - start) as usize) {
        return fail(uc, libc::EMSGSIZE);
    }
    let memory = mem();
    let slice = memory.bytes(start, (end - start) as usize);
    let Some(skipped) = skip_section_in_slice(slice, 0, section, count) else {
        return fail(uc, libc::EMSGSIZE);
    };
    Ret::U32(skipped as u32)
}

fn parse_record(uc: &Uc, handle: u32, section: i32, record_index: i32, record_out: u32) -> Ret {
    if !range_mapped(handle, MESSAGE_STRUCT_BYTES) || !range_mapped(record_out, RECORD_STRUCT_BYTES) {
        return fail(uc, libc::EINVAL);
    }
    if !(0..SECTION_COUNT as i32).contains(&section) || record_index < -1 {
        return fail(uc, libc::ENODEV);
    }
    let memory = mem();
    let message = memory.read_u32(handle);
    let end = memory.read_u32(handle + MESSAGE_OFFSET_END);
    let section_count = i32::from(memory.read_u16(handle + MESSAGE_OFFSET_COUNTS + section as u32 * 2));
    let cached_section = memory.read_u32(handle + MESSAGE_OFFSET_SECTION) as i32;
    let cached_index = memory.read_u32(handle + MESSAGE_OFFSET_RECORD_INDEX) as i32;
    let cached_cursor = memory.read_u32(handle + MESSAGE_OFFSET_CURSOR);
    let target_index = if record_index == -1 {
        if cached_section == section && cached_index >= 0 {
            cached_index
        } else {
            0
        }
    } else {
        record_index
    };
    if target_index >= section_count {
        return fail(uc, libc::ENODEV);
    }
    if end < message || !range_mapped(message, (end - message) as usize) {
        return fail(uc, libc::EMSGSIZE);
    }
    let (mut cursor_address, start_index) =
        if cached_section == section && cached_index >= 0 && target_index >= cached_index && cached_cursor >= message {
            (cached_cursor, cached_index)
        } else {
            (
                memory.read_u32(handle + MESSAGE_OFFSET_SECTIONS + section as u32 * 4),
                0,
            )
        };
    if cursor_address < message || cursor_address > end {
        return fail(uc, libc::EMSGSIZE);
    }
    let packet = memory.bytes(message, (end - message) as usize);
    let mut cursor = (cursor_address - message) as usize;
    if target_index > start_index {
        let Some(skipped) = skip_section_in_slice(packet, cursor, section, target_index - start_index) else {
            return fail(uc, libc::EMSGSIZE);
        };
        cursor += skipped;
    }
    let Some((wire_name, consumed)) = unpack_wire_slice(packet, cursor) else {
        return fail(uc, libc::EMSGSIZE);
    };
    let Some(presentation) = wire_to_presentation(&wire_name) else {
        return fail(uc, libc::EMSGSIZE);
    };
    if presentation.len() >= MAX_PRESENTATION_BYTES {
        return fail(uc, libc::EMSGSIZE);
    }
    cursor += consumed;
    if cursor + DNS_QUESTION_TAIL_BYTES > packet.len() {
        return fail(uc, libc::EMSGSIZE);
    }
    let record_type = u16::from_be_bytes([packet[cursor], packet[cursor + 1]]);
    let record_class = u16::from_be_bytes([packet[cursor + 2], packet[cursor + 3]]);
    cursor += DNS_QUESTION_TAIL_BYTES;
    let (ttl, rdata_length, rdata_address) = if section == 0 {
        (0u32, 0u16, 0u32)
    } else {
        if cursor + DNS_RECORD_TTL_RDLENGTH_BYTES > packet.len() {
            return fail(uc, libc::EMSGSIZE);
        }
        let ttl = u32::from_be_bytes([
            packet[cursor],
            packet[cursor + 1],
            packet[cursor + 2],
            packet[cursor + 3],
        ]);
        let rdata_length = u16::from_be_bytes([packet[cursor + 4], packet[cursor + 5]]);
        cursor += DNS_RECORD_TTL_RDLENGTH_BYTES;
        if cursor + usize::from(rdata_length) > packet.len() {
            return fail(uc, libc::EMSGSIZE);
        }
        let rdata_address = message + cursor as u32;
        cursor += usize::from(rdata_length);
        (ttl, rdata_length, rdata_address)
    };
    cursor_address = message + cursor as u32;
    memory.write_bytes(record_out, presentation.as_bytes());
    memory.write_u8(record_out + presentation.len() as u32, 0);
    memory.write_u16(record_out + RECORD_OFFSET_TYPE, record_type);
    memory.write_u16(record_out + RECORD_OFFSET_CLASS, record_class);
    memory.write_u32(record_out + RECORD_OFFSET_TTL, ttl);
    memory.write_u16(record_out + RECORD_OFFSET_RDLENGTH, rdata_length);
    memory.write_u32(record_out + RECORD_OFFSET_RDATA, rdata_address);
    memory.write_u32(handle + MESSAGE_OFFSET_SECTION, section as u32);
    memory.write_u32(handle + MESSAGE_OFFSET_RECORD_INDEX, (target_index + 1) as u32);
    memory.write_u32(handle + MESSAGE_OFFSET_CURSOR, cursor_address);
    Ret::U32(0)
}

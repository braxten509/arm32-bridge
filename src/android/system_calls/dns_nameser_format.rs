//! BIND 9 `<arpa/nameser.h>` TTL and resource-record presentation formatting (`__ns_format_ttl`, `__ns_sprintrr*`).
//!
//! Used by `super::dns_nameser::handler`. Uses `super::dns_nameser_names` for bounds-checked
//! guest reads, wire unpacking, and canonicalization, `super::dns_symbols` for class/type
//! names, and `crate::engine::runtime`.
//!
//! Formats standard DNS record types (`A`, `AAAA`, `NS`, `CNAME`, `PTR`, `MX`, `SOA`, `TXT`,
//! `SRV`) and emits RFC 3597 `\# <length> <hex>` fallback notation for all other record types.
//!
//! Main parts, in order: struct/record-type constants, `handler` dispatch, TTL formatter, and
//! resource-record RDATA formatters.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::dns_nameser_names::{
    canonicalize_bytes, fail, range_mapped, read_guest_text_bytes, unpack_wire_slice, wire_to_presentation,
    write_text_buffer, MAX_PRESENTATION_BYTES,
};
use super::dns_symbols::{CLASS_SYMBOLS, TYPE_SYMBOLS};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

const MESSAGE_STRUCT_BYTES: usize = 48;
const RECORD_STRUCT_BYTES: usize = 1044;
const MAX_RDATA_BYTES: usize = 65_535;
const SOA_TIMERS_BYTES: usize = 20;

const MESSAGE_OFFSET_END: u32 = 4;
const RECORD_OFFSET_TYPE: u32 = 1026;
const RECORD_OFFSET_CLASS: u32 = 1028;
const RECORD_OFFSET_TTL: u32 = 1032;
const RECORD_OFFSET_RDLENGTH: u32 = 1036;
const RECORD_OFFSET_RDATA: u32 = 1040;

const RECORD_TYPE_IPV4: i32 = 1;
const RECORD_TYPE_NAMESERVER: i32 = 2;
const RECORD_TYPE_CNAME: i32 = 5;
const RECORD_TYPE_SOA: i32 = 6;
const RECORD_TYPE_POINTER: i32 = 12;
const RECORD_TYPE_MAIL_EXCHANGE: i32 = 15;
const RECORD_TYPE_TEXT: i32 = 16;
const RECORD_TYPE_IPV6: i32 = 28;
const RECORD_TYPE_SERVICE: i32 = 33;

/// Dispatches `__ns_format_ttl`, `__ns_sprintrr`, and `__ns_sprintrrf`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__ns_format_ttl" => handler!(|uc, args| {
            let (seconds, destination, destination_size) = (args.u32(), args.u32(), args.u32());
            let formatted = format_bind_ttl(seconds);
            let total = formatted.len() + 1;
            if total > destination_size as usize || !range_mapped(destination, total) {
                return Ret::U32(u32::MAX);
            }
            let memory = mem();
            memory.write_bytes(destination, formatted.as_bytes());
            memory.write_u8(destination + formatted.len() as u32, 0);
            Ret::U32(formatted.len() as u32)
        }),
        "__ns_sprintrr" => handler!(|uc, args| {
            let (handle, record, name_context, origin, buffer, buffer_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if !range_mapped(handle, MESSAGE_STRUCT_BYTES) || !range_mapped(record, RECORD_STRUCT_BYTES) {
                return fail(uc, libc::EINVAL);
            }
            let memory = mem();
            let message = memory.read_u32(handle);
            let end = memory.read_u32(handle + MESSAGE_OFFSET_END);
            let message_length = end.saturating_sub(message);
            let record_type = i32::from(memory.read_u16(record + RECORD_OFFSET_TYPE));
            let record_class = i32::from(memory.read_u16(record + RECORD_OFFSET_CLASS));
            let ttl = memory.read_u32(record + RECORD_OFFSET_TTL);
            let rdata_length = u32::from(memory.read_u16(record + RECORD_OFFSET_RDLENGTH));
            let rdata = memory.read_u32(record + RECORD_OFFSET_RDATA);
            format_resource_record(
                uc,
                message,
                message_length,
                record,
                record_class,
                record_type,
                ttl,
                rdata,
                rdata_length,
                name_context,
                origin,
                buffer,
                buffer_size,
            )
        }),
        "__ns_sprintrrf" => handler!(|uc, args| {
            let (message, message_length, owner_name, record_class, record_type, ttl) =
                (args.u32(), args.u32(), args.u32(), args.i32(), args.i32(), args.u32());
            let (rdata, rdata_length, name_context, origin, buffer, buffer_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            format_resource_record(
                uc,
                message,
                message_length,
                owner_name,
                record_class,
                record_type,
                ttl,
                rdata,
                rdata_length,
                name_context,
                origin,
                buffer,
                buffer_size,
            )
        }),
        _ => None,
    }
}

fn format_bind_ttl(mut seconds: u32) -> String {
    if seconds == 0 {
        return String::from("0S");
    }
    let mut parts = Vec::new();
    for (unit, lower, upper) in [
        (604_800, 'w', 'W'),
        (86_400, 'd', 'D'),
        (3_600, 'h', 'H'),
        (60, 'm', 'M'),
        (1, 's', 'S'),
    ] {
        let count = seconds / unit;
        seconds %= unit;
        if count > 0 {
            parts.push((count, lower, upper));
        }
    }
    if parts.len() == 1 {
        let (count, _, upper) = parts[0];
        format!("{count}{upper}")
    } else {
        let mut output = String::new();
        for (count, lower, _) in parts {
            output.push_str(&format!("{count}{lower}"));
        }
        output
    }
}

fn format_resource_record(
    uc: &Uc,
    message: u32,
    message_length: u32,
    owner_address: u32,
    record_class: i32,
    record_type: i32,
    ttl: u32,
    rdata_address: u32,
    rdata_length: u32,
    name_context: u32,
    origin: u32,
    buffer: u32,
    buffer_size: u32,
) -> Ret {
    if rdata_length as usize > MAX_RDATA_BYTES {
        return fail(uc, libc::EMSGSIZE);
    }
    let owner_bytes = read_guest_text_bytes(owner_address, MAX_PRESENTATION_BYTES)
        .filter(|bytes| !bytes.is_empty())
        .or_else(|| read_guest_text_bytes(name_context, MAX_PRESENTATION_BYTES))
        .unwrap_or_default();
    let owner_canonical = canonicalize_bytes(&owner_bytes);
    let display_owner = format_owner_with_origin(&owner_canonical, origin);
    let class_text = CLASS_SYMBOLS
        .iter()
        .find(|&&(number, _, _)| number == record_class)
        .map_or_else(|| format!("CLASS{record_class}"), |&(_, short, _)| short.to_string());
    let type_text = TYPE_SYMBOLS
        .iter()
        .find(|&&(number, _, _)| number == record_type)
        .map_or_else(|| format!("TYPE{record_type}"), |&(_, short, _)| short.to_string());

    let memory = mem();
    let rdata_bytes = if rdata_length > 0 {
        if !range_mapped(rdata_address, rdata_length as usize) {
            return fail(uc, libc::EMSGSIZE);
        }
        memory.bytes(rdata_address, rdata_length as usize).to_vec()
    } else {
        Vec::new()
    };
    let packet = if message != 0 && message_length > 0 && range_mapped(message, message_length as usize) {
        Some(memory.bytes(message, message_length as usize))
    } else {
        None
    };
    let rdata_offset = if message != 0 && rdata_address >= message {
        Some((rdata_address - message) as usize)
    } else {
        None
    };
    let formatted_rdata = format_rdata(record_type, &rdata_bytes, packet, rdata_offset);
    let ttl_text = format_bind_ttl(ttl);
    let line = if formatted_rdata.is_empty() {
        format!("{display_owner}\t{ttl_text}\t{class_text}\t{type_text}")
    } else {
        format!("{display_owner}\t{ttl_text}\t{class_text}\t{type_text}\t{formatted_rdata}")
    };
    write_text_buffer(uc, buffer, buffer_size, line.as_bytes(), false, libc::ENOSPC)
}

fn format_owner_with_origin(owner_canonical: &[u8], origin_address: u32) -> String {
    if let Some(origin_raw) = read_guest_text_bytes(origin_address, MAX_PRESENTATION_BYTES) {
        let origin_canonical = canonicalize_bytes(&origin_raw);
        if owner_canonical.eq_ignore_ascii_case(&origin_canonical) {
            return String::from("@");
        }
        if owner_canonical.len() > origin_canonical.len() + 1 {
            let split = owner_canonical.len() - origin_canonical.len();
            if owner_canonical[split - 1] == b'.' && owner_canonical[split..].eq_ignore_ascii_case(&origin_canonical) {
                return String::from_utf8_lossy(&owner_canonical[..split - 1]).into_owned();
            }
        }
    }
    String::from_utf8_lossy(owner_canonical).into_owned()
}

fn decode_rdata_name(
    packet: Option<&[u8]>,
    rdata_offset: Option<usize>,
    rdata: &[u8],
    inner: usize,
) -> Option<(String, usize)> {
    if inner >= rdata.len() {
        return None;
    }
    if let (Some(packet), Some(base)) = (packet, rdata_offset) {
        if base + inner < packet.len() {
            let (wire, consumed) = unpack_wire_slice(packet, base + inner)?;
            if inner + consumed > rdata.len() {
                return None;
            }
            let text = wire_to_presentation(&wire)?;
            return Some((
                String::from_utf8_lossy(&canonicalize_bytes(text.as_bytes())).into_owned(),
                consumed,
            ));
        }
    }
    let (wire, consumed) = unpack_wire_slice(rdata, inner)?;
    if inner + consumed > rdata.len() {
        return None;
    }
    let text = wire_to_presentation(&wire)?;
    Some((
        String::from_utf8_lossy(&canonicalize_bytes(text.as_bytes())).into_owned(),
        consumed,
    ))
}

fn format_rdata(record_type: i32, rdata: &[u8], packet: Option<&[u8]>, rdata_offset: Option<usize>) -> String {
    match record_type {
        RECORD_TYPE_IPV4 if rdata.len() == 4 => Ipv4Addr::new(rdata[0], rdata[1], rdata[2], rdata[3]).to_string(),
        RECORD_TYPE_IPV6 if rdata.len() == 16 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(rdata);
            Ipv6Addr::from(octets).to_string()
        }
        RECORD_TYPE_NAMESERVER | RECORD_TYPE_CNAME | RECORD_TYPE_POINTER => {
            if let Some((name, _)) = decode_rdata_name(packet, rdata_offset, rdata, 0) {
                return name;
            }
            format_generic_rdata(rdata)
        }
        RECORD_TYPE_MAIL_EXCHANGE if rdata.len() >= 3 => {
            let preference = u16::from_be_bytes([rdata[0], rdata[1]]);
            if let Some((exchange, _)) = decode_rdata_name(packet, rdata_offset, rdata, 2) {
                return format!("{preference} {exchange}");
            }
            format_generic_rdata(rdata)
        }
        RECORD_TYPE_SOA => {
            if let Some((primary_name, first)) = decode_rdata_name(packet, rdata_offset, rdata, 0) {
                if let Some((mailbox_name, second)) = decode_rdata_name(packet, rdata_offset, rdata, first) {
                    let tail = first + second;
                    if tail + SOA_TIMERS_BYTES <= rdata.len() {
                        let serial =
                            u32::from_be_bytes([rdata[tail], rdata[tail + 1], rdata[tail + 2], rdata[tail + 3]]);
                        let refresh =
                            u32::from_be_bytes([rdata[tail + 4], rdata[tail + 5], rdata[tail + 6], rdata[tail + 7]]);
                        let retry =
                            u32::from_be_bytes([rdata[tail + 8], rdata[tail + 9], rdata[tail + 10], rdata[tail + 11]]);
                        let expire = u32::from_be_bytes([
                            rdata[tail + 12],
                            rdata[tail + 13],
                            rdata[tail + 14],
                            rdata[tail + 15],
                        ]);
                        let minimum = u32::from_be_bytes([
                            rdata[tail + 16],
                            rdata[tail + 17],
                            rdata[tail + 18],
                            rdata[tail + 19],
                        ]);
                        return format!("{primary_name} {mailbox_name} {serial} {refresh} {retry} {expire} {minimum}");
                    }
                }
            }
            format_generic_rdata(rdata)
        }
        RECORD_TYPE_TEXT => format_text_rdata(rdata),
        RECORD_TYPE_SERVICE if rdata.len() >= 7 => {
            let priority = u16::from_be_bytes([rdata[0], rdata[1]]);
            let weight = u16::from_be_bytes([rdata[2], rdata[3]]);
            let port = u16::from_be_bytes([rdata[4], rdata[5]]);
            if let Some((target, _)) = decode_rdata_name(packet, rdata_offset, rdata, 6) {
                return format!("{priority} {weight} {port} {target}");
            }
            format_generic_rdata(rdata)
        }
        _ => format_generic_rdata(rdata),
    }
}

fn format_text_rdata(rdata: &[u8]) -> String {
    let mut parts = Vec::new();
    let mut cursor = 0usize;
    while cursor < rdata.len() {
        let length = usize::from(rdata[cursor]);
        cursor += 1;
        if cursor + length > rdata.len() {
            return format_generic_rdata(rdata);
        }
        let mut quoted = String::with_capacity(length + 2);
        quoted.push('"');
        for &byte in &rdata[cursor..cursor + length] {
            if byte == b'"' || byte == b'\\' {
                quoted.push('\\');
                quoted.push(char::from(byte));
            } else if (0x20..=0x7E).contains(&byte) {
                quoted.push(char::from(byte));
            } else {
                quoted.push_str(&format!("\\{byte:03}"));
            }
        }
        quoted.push('"');
        parts.push(quoted);
        cursor += length;
    }
    parts.join(" ")
}

fn format_generic_rdata(rdata: &[u8]) -> String {
    if rdata.is_empty() {
        return String::from("\\# 0");
    }
    let mut output = format!("\\# {} ", rdata.len());
    for byte in rdata {
        output.push_str(&format!("{byte:02X}"));
    }
    output
}

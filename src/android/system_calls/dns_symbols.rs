//! DNS symbol lookup tables (`__p_class_syms`, `__p_type_syms`) and BIND formatting helpers.
//!
//! Used by `super::sockets::handler` and `super::data_import`. Uses `super::dns_packets`,
//! `super::libc_calls::write_to_file`, and `crate::engine::runtime`.
//!
//! Implements `__sym_ston`/`__sym_ntos`/`__sym_ntop`, `__p_class`/`__p_type`/`__p_rcode`/
//! `__p_option`/`__p_time`/`__p_secstodate`, and `__p_cdname`/`__p_cdnname`/`__p_fqname`/
//! `__p_fqnname`/`__p_query`/`__fp_query`/`__fp_nquery`.
//!
//! Main parts, in order: class/type/rcode/option tables, `data_import` table builders, `handler`
//! dispatch, symbol lookup helpers, and DNS packet printing.

use super::dns_packets::decode_wire_name;
use super::libc_calls::write_to_file;
use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret, Shared};
use crate::handler;

const RESOLVER_SYMBOL_SIZE: u32 = 12;
const DEFAULT_QUERY_SIZE: usize = 512;

pub(super) const CLASS_SYMBOLS: &[(i32, &str, &str)] = &[
    (1, "IN", "Internet"),
    (3, "CHAOS", "MIT Chaos-net"),
    (4, "HS", "MIT Hesiod"),
    (4, "HESIOD", "MIT Hesiod"),
    (254, "NONE", "none"),
    (255, "ANY", "any"),
    (1, "IN", "Internet"),
];

pub(super) const TYPE_SYMBOLS: &[(i32, &str, &str)] = &[
    (1, "A", "address"),
    (2, "NS", "name server"),
    (3, "MD", "mail destination (deprecated)"),
    (4, "MF", "mail forwarder (deprecated)"),
    (5, "CNAME", "canonical name"),
    (6, "SOA", "start of authority"),
    (7, "MB", "mailbox"),
    (8, "MG", "mail group member"),
    (9, "MR", "mail rename"),
    (10, "NULL", "null"),
    (11, "WKS", "well-known service (deprecated)"),
    (12, "PTR", "domain name pointer"),
    (13, "HINFO", "host information"),
    (14, "MINFO", "mailbox information"),
    (15, "MX", "mail exchanger"),
    (16, "TXT", "text"),
    (17, "RP", "responsible person"),
    (18, "AFSDB", "DCE or AFS server"),
    (19, "X25", "X25 address"),
    (20, "ISDN", "ISDN address"),
    (21, "RT", "router"),
    (22, "NSAP", "nsap address"),
    (23, "NSAP_PTR", "domain name pointer"),
    (24, "SIG", "signature"),
    (25, "KEY", "key"),
    (26, "PX", "mapping information"),
    (27, "GPOS", "geographical position (withdrawn)"),
    (28, "AAAA", "IPv6 address"),
    (29, "LOC", "location"),
    (30, "NXT", "next valid name (unimplemented)"),
    (31, "EID", "endpoint identifier"),
    (32, "NIMLOC", "NIMROD locator"),
    (33, "SRV", "server selection"),
    (34, "ATMA", "ATM address"),
    (35, "NAPTR", "naming authority pointer"),
    (36, "KX", "key exchange"),
    (37, "CERT", "certificate"),
    (38, "A6", "IPv6 address (experimental)"),
    (39, "DNAME", "non-terminal DNAME"),
    (41, "OPT", "EDNS0 option"),
    (42, "APL", "address prefix list"),
    (43, "DS", "delegation signer"),
    (44, "SSHFP", "SSH fingerprint"),
    (45, "IPSECKEY", "IPSEC key"),
    (46, "RRSIG", "RRset signature"),
    (47, "NSEC", "next secure"),
    (48, "DNSKEY", "DNS key"),
    (49, "DHCID", "DHCP identifier"),
    (50, "NSEC3", "next secure v3"),
    (51, "NSEC3PARAM", "NSEC3 parameters"),
    (52, "TLSA", "TLSA"),
    (99, "SPF", "SPF"),
    (249, "TKEY", "transaction key"),
    (250, "TSIG", "transaction signature"),
    (251, "IXFR", "incremental zone transfer"),
    (252, "AXFR", "zone transfer"),
    (253, "MAILB", "mailbox-related data"),
    (254, "MAILA", "mail agent"),
    (255, "ANY", "\"any\""),
    (256, "URI", "URI"),
    (257, "CAA", "certification authority authorization"),
];

const RCODE_NAMES: &[(i32, &str)] = &[
    (0, "NOERROR"),
    (1, "FORMERR"),
    (2, "SERVFAIL"),
    (3, "NXDOMAIN"),
    (4, "NOTIMP"),
    (5, "REFUSED"),
    (6, "YXDOMAIN"),
    (7, "YXRRSET"),
    (8, "NXRRSET"),
    (9, "NOTAUTH"),
    (10, "NOTZONE"),
    (16, "BADVERS"),
];

const OPTION_NAMES: &[(u32, &str)] = &[
    (0x0000_0001, "init"),
    (0x0000_0002, "debug"),
    (0x0000_0004, "aaonly(unimpl)"),
    (0x0000_0008, "usevc"),
    (0x0000_0010, "primry(unimpl)"),
    (0x0000_0020, "igntc"),
    (0x0000_0040, "recurse"),
    (0x0000_0080, "defnam"),
    (0x0000_0100, "stayopen"),
    (0x0000_0200, "dnsrch"),
    (0x0000_0400, "insecure1"),
    (0x0000_0800, "insecure2"),
    (0x0000_1000, "noaliases"),
    (0x0000_2000, "inet6"),
    (0x0000_4000, "rotate"),
    (0x0000_8000, "no-check-names"),
    (0x0001_0000, "keep-tsig"),
    (0x0002_0000, "blast"),
    (0x0010_0000, "edns0"),
];

/// Allocates and populates the guest `__p_class_syms` table (`struct res_sym[]`).
pub(super) fn write_class_syms(runtime: &mut Shared) -> u32 {
    write_symbol_table(runtime, CLASS_SYMBOLS)
}

/// Allocates and populates the guest `__p_type_syms` table (`struct res_sym[]`).
pub(super) fn write_type_syms(runtime: &mut Shared) -> u32 {
    write_symbol_table(runtime, TYPE_SYMBOLS)
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__sym_ston" => handler!(|uc, args| {
            let (table, text_address, success_out) = (args.u32(), args.u32(), args.u32());
            Ret::U32(symbol_string_to_number(table, text_address, success_out) as u32)
        }),
        "__sym_ntos" => handler!(|uc, args| {
            let (table, number, success_out) = (args.u32(), args.i32(), args.u32());
            Ret::U32(symbol_number_to_text(table, number, success_out, false))
        }),
        "__sym_ntop" => handler!(|uc, args| {
            let (table, number, success_out) = (args.u32(), args.i32(), args.u32());
            Ret::U32(symbol_number_to_text(table, number, success_out, true))
        }),
        "__p_class" => handler!(|uc, args| {
            let class = args.i32();
            let text = CLASS_SYMBOLS
                .iter()
                .find(|&&(number, _, _)| number == class)
                .map_or_else(|| format!("CLASS{class}"), |&(_, short, _)| short.to_string());
            Ret::U32(shared().cached_cstr(format!("p_class:{class}"), &text))
        }),
        "__p_type" => handler!(|uc, args| {
            let kind = args.i32();
            let text = TYPE_SYMBOLS
                .iter()
                .find(|&&(number, _, _)| number == kind)
                .map_or_else(|| format!("TYPE{kind}"), |&(_, short, _)| short.to_string());
            Ret::U32(shared().cached_cstr(format!("p_type:{kind}"), &text))
        }),
        "__p_rcode" => handler!(|uc, args| {
            let code = args.i32();
            let text = RCODE_NAMES
                .iter()
                .find(|&&(number, _)| number == code)
                .map_or_else(|| format!("{code}"), |&(_, short)| short.to_string());
            Ret::U32(shared().cached_cstr(format!("p_rcode:{code}"), &text))
        }),
        "__p_option" => handler!(|uc, args| {
            let option = args.u32();
            let text = OPTION_NAMES
                .iter()
                .find(|&&(flag, _)| flag == option)
                .map_or_else(|| format!("?{option:#x}?"), |&(_, label)| label.to_string());
            Ret::U32(shared().cached_cstr(format!("p_option:{option:#x}"), &text))
        }),
        "__p_time" => handler!(|uc, args| {
            let seconds = args.u32();
            let text = format_dns_duration(seconds);
            Ret::U32(shared().cached_cstr(format!("p_time:{seconds}"), &text))
        }),
        "__p_secstodate" => handler!(|uc, args| {
            let seconds = args.u32();
            let text = format_utc_timestamp(i64::from(seconds));
            Ret::U32(shared().cached_cstr(format!("p_secstodate:{seconds}"), &text))
        }),
        "__p_cdname" => handler!(|uc, args| {
            let (cursor, message, file) = (args.u32(), args.u32(), args.u32());
            Ret::U32(print_compressed_name(
                cursor,
                message,
                message.saturating_add(DEFAULT_QUERY_SIZE as u32),
                file,
            ))
        }),
        "__p_cdnname" => handler!(|uc, args| {
            let (cursor, message, end_of_message, file) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(print_compressed_name(cursor, message, end_of_message, file))
        }),
        "__p_fqnname" => handler!(|uc, args| {
            let (cursor, message, length, name_out, name_length) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.i32());
            Ret::U32(format_fqn_name(cursor, message, length, name_out, name_length))
        }),
        "__p_fqname" => handler!(|uc, args| {
            let (cursor, message, file) = (args.u32(), args.u32(), args.u32());
            Ret::U32(print_fq_name(cursor, message, file))
        }),
        "__p_query" => handler!(|uc, args| {
            let message = args.u32();
            let stdout = super::data_import("__sF") + 84;
            print_dns_packet(message, DEFAULT_QUERY_SIZE as i32, stdout);
            Ret::Void
        }),
        "__fp_query" => handler!(|uc, args| {
            let (message, file) = (args.u32(), args.u32());
            print_dns_packet(message, DEFAULT_QUERY_SIZE as i32, file);
            Ret::Void
        }),
        "__fp_nquery" => handler!(|uc, args| {
            let (message, length, file) = (args.u32(), args.i32(), args.u32());
            print_dns_packet(message, length, file);
            Ret::Void
        }),
        _ => None,
    }
}

fn write_symbol_table(runtime: &mut Shared, entries: &[(i32, &str, &str)]) -> u32 {
    let table = runtime.misc_alloc((entries.len() as u32 + 1) * RESOLVER_SYMBOL_SIZE, 4);
    let memory = mem();
    for (i, &(number, short, human)) in entries.iter().enumerate() {
        let short_address = runtime.misc_cstr(short);
        let human_address = runtime.misc_cstr(human);
        let entry = table + i as u32 * RESOLVER_SYMBOL_SIZE;
        memory.write_u32(entry, number as u32);
        memory.write_u32(entry + 4, short_address);
        memory.write_u32(entry + 8, human_address);
    }
    let sentinel = table + entries.len() as u32 * RESOLVER_SYMBOL_SIZE;
    memory.write_u32(sentinel, 0);
    memory.write_u32(sentinel + 4, 0);
    memory.write_u32(sentinel + 8, 0);
    table
}

fn symbol_string_to_number(table: u32, text_address: u32, success_out: u32) -> i32 {
    if table == 0 || text_address == 0 {
        if success_out != 0 {
            mem().write_u32(success_out, 0);
        }
        return 0;
    }
    let memory = mem();
    let needle = memory.string(text_address);
    let mut offset = 0u32;
    loop {
        let entry = table + offset * RESOLVER_SYMBOL_SIZE;
        let number = memory.read_u32(entry) as i32;
        let name_address = memory.read_u32(entry + 4);
        if name_address == 0 {
            if success_out != 0 {
                memory.write_u32(success_out, 0);
            }
            return number;
        }
        if memory.string(name_address).eq_ignore_ascii_case(&needle) {
            if success_out != 0 {
                memory.write_u32(success_out, 1);
            }
            return number;
        }
        offset += 1;
        if offset > 512 {
            if success_out != 0 {
                memory.write_u32(success_out, 0);
            }
            return 0;
        }
    }
}

fn symbol_number_to_text(table: u32, target: i32, success_out: u32, human_name: bool) -> u32 {
    let memory = mem();
    if table != 0 {
        let mut offset = 0u32;
        loop {
            let entry = table + offset * RESOLVER_SYMBOL_SIZE;
            let number = memory.read_u32(entry) as i32;
            let name_address = memory.read_u32(entry + 4);
            let human_address = memory.read_u32(entry + 8);
            if name_address == 0 {
                break;
            }
            if number == target {
                if success_out != 0 {
                    memory.write_u32(success_out, 1);
                }
                return if human_name && human_address != 0 {
                    human_address
                } else {
                    name_address
                };
            }
            offset += 1;
            if offset > 512 {
                break;
            }
        }
    }
    if success_out != 0 {
        memory.write_u32(success_out, 0);
    }
    let fallback = format!("{target}");
    shared().cached_cstr(format!("sym_unknown:{target}"), &fallback)
}

fn format_dns_duration(mut seconds: u32) -> String {
    if seconds == 0 {
        return "0s".into();
    }
    let mut output = String::new();
    for (unit, label) in [(604_800, 'w'), (86_400, 'd'), (3_600, 'h'), (60, 'm'), (1, 's')] {
        let count = seconds / unit;
        seconds %= unit;
        if count > 0 {
            output.push_str(&format!("{count}{label}"));
        }
    }
    output
}

fn format_utc_timestamp(seconds: i64) -> String {
    let timestamp = seconds as libc::time_t;
    let mut broken: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::gmtime_r(&timestamp, &mut broken) }.is_null() {
        return "19700101000000".into();
    }
    format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}",
        broken.tm_year + 1900,
        broken.tm_mon + 1,
        broken.tm_mday,
        broken.tm_hour,
        broken.tm_min,
        broken.tm_sec
    )
}

fn print_compressed_name(cursor: u32, message: u32, end_of_message: u32, file: u32) -> u32 {
    if message == 0 || cursor < message || end_of_message <= cursor {
        return 0;
    }
    let decoded = {
        let memory = mem();
        let packet = memory.bytes(message, (end_of_message - message) as usize);
        decode_wire_name(packet, (cursor - message) as usize)
    };
    let Some((name, consumed)) = decoded else {
        return 0;
    };
    let text = if name.is_empty() { "." } else { &name };
    if file != 0 {
        let _ = write_to_file(file, text.as_bytes());
    }
    cursor + consumed as u32
}

fn format_fqn_name(cursor: u32, message: u32, length: i32, name_out: u32, name_length: i32) -> u32 {
    if message == 0 || length <= 0 || cursor < message || cursor >= message + length as u32 {
        return 0;
    }
    let decoded = {
        let memory = mem();
        let packet = memory.bytes(message, length as usize);
        decode_wire_name(packet, (cursor - message) as usize)
    };
    let Some((mut text, consumed)) = decoded else {
        return 0;
    };
    if !text.ends_with('.') {
        text.push('.');
    }
    if name_out != 0 && name_length > 0 {
        let bytes = text.as_bytes();
        let copy_len = bytes.len().min((name_length - 1) as usize);
        let memory = mem();
        memory.write_bytes(name_out, &bytes[..copy_len]);
        memory.write_u8(name_out + copy_len as u32, 0);
    }
    cursor + consumed as u32
}

fn print_fq_name(cursor: u32, message: u32, file: u32) -> u32 {
    if message == 0 || cursor < message {
        return 0;
    }
    let decoded = {
        let memory = mem();
        let packet = memory.bytes(message, DEFAULT_QUERY_SIZE);
        decode_wire_name(packet, (cursor - message) as usize)
    };
    let Some((mut text, consumed)) = decoded else {
        return 0;
    };
    if !text.ends_with('.') {
        text.push('.');
    }
    if file != 0 {
        let _ = write_to_file(file, text.as_bytes());
    }
    cursor + consumed as u32
}

fn print_dns_packet(message: u32, length: i32, file: u32) {
    if message == 0 || file == 0 || length < 12 {
        return;
    }
    let text = {
        let memory = mem();
        let packet = memory.bytes(message, length as usize);
        let id = u16::from_be_bytes([packet[0], packet[1]]);
        let flags = u16::from_be_bytes([packet[2], packet[3]]);
        let qdcount = u16::from_be_bytes([packet[4], packet[5]]);
        let ancount = u16::from_be_bytes([packet[6], packet[7]]);
        let nscount = u16::from_be_bytes([packet[8], packet[9]]);
        let arcount = u16::from_be_bytes([packet[10], packet[11]]);
        let opcode = (flags >> 11) & 0xF;
        let rcode = i32::from(flags & 0xF);
        let status = RCODE_NAMES
            .iter()
            .find(|&&(number, _)| number == rcode)
            .map_or("UNKNOWN", |&(_, label)| label);
        let mut output = format!(
            ";; ->>HEADER<<- opcode: {opcode}, status: {status}, id: {id}\n;; QUERY: {qdcount}, ANSWER: {ancount}, AUTHORITY: {nscount}, ADDITIONAL: {arcount}\n"
        );
        let mut offset = 12usize;
        for _ in 0..qdcount {
            let Some((name, consumed)) = decode_wire_name(packet, offset) else {
                break;
            };
            offset += consumed;
            if offset + 4 > packet.len() {
                break;
            }
            let qtype = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
            let qclass = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]);
            offset += 4;
            output.push_str(&format!("; {name}.\tCLASS{qclass}\tTYPE{qtype}\n"));
        }
        output
    };
    let _ = write_to_file(file, text.as_bytes());
}

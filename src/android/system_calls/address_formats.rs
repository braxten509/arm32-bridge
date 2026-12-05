//! Network byte-order, IPv4 BSD/NSAP, and Ethernet address conversion helpers.
//!
//! Used by `super::sockets::handler` to dispatch `htonl`/`htons`/`ntohl`/`ntohs`, `inet_aton`,
//! `inet_network`, `inet_netof`, `inet_lnaof`, `inet_makeaddr`, `inet_nsap_*`, and `ether_*`.
//! Uses `crate::engine::runtime` for guest memory and shared static result buffers.
//!
//! Main parts, in order: static buffer constants, `handler` dispatch, BSD IPv4/NSAP parsers,
//! Ethernet formatters, and shared static buffer accessors.

use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret};
use crate::handler;

const ETHER_TEXT_CAPACITY: u32 = 32;
const NSAP_TEXT_CAPACITY: u32 = 128;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "htonl" | "ntohl" => handler!(|uc, args| Ret::U32(args.u32().swap_bytes())),
        "htons" | "ntohs" => handler!(|uc, args| Ret::U32(u32::from((args.u32() as u16).swap_bytes()))),
        "inet_aton" => handler!(|uc, args| {
            let (text_address, out_address) = (args.u32(), args.u32());
            if text_address == 0 {
                return Ret::U32(0);
            }
            let text = mem().string(text_address);
            match parse_ipv4_bsd(&text) {
                Some(host_order) => {
                    if out_address != 0 {
                        mem().write_u32(out_address, host_order.to_be());
                    }
                    Ret::U32(1)
                }
                None => Ret::U32(0),
            }
        }),
        "inet_network" => handler!(|uc, args| {
            let text_address = args.u32();
            if text_address == 0 {
                return Ret::U32(u32::MAX);
            }
            let text = mem().string(text_address);
            Ret::U32(parse_ipv4_network(&text).unwrap_or(u32::MAX))
        }),
        "inet_netof" => handler!(|uc, args| {
            let host = u32::from_be(args.u32());
            let network = if (host & 0x8000_0000) == 0 {
                host >> 24
            } else if (host & 0xC000_0000) == 0x8000_0000 {
                host >> 16
            } else {
                host >> 8
            };
            Ret::U32(network)
        }),
        "inet_lnaof" => handler!(|uc, args| {
            let host = u32::from_be(args.u32());
            let local = if (host & 0x8000_0000) == 0 {
                host & 0x00FF_FFFF
            } else if (host & 0xC000_0000) == 0x8000_0000 {
                host & 0x0000_FFFF
            } else {
                host & 0x0000_00FF
            };
            Ret::U32(local)
        }),
        "inet_makeaddr" => handler!(|uc, args| {
            let (network, host) = (args.u32(), args.u32());
            let combined = if network < 128 {
                (network << 24) | (host & 0x00FF_FFFF)
            } else if network < 65536 {
                (network << 16) | (host & 0x0000_FFFF)
            } else if network < 16_777_216 {
                (network << 8) | (host & 0x0000_00FF)
            } else {
                network | host
            };
            Ret::U32(combined.to_be())
        }),
        "inet_nsap_addr" => handler!(|uc, args| {
            let (ascii_address, binary_address, limit) = (args.u32(), args.u32(), args.i32());
            if ascii_address == 0 || binary_address == 0 || limit <= 0 {
                return Ret::U32(0);
            }
            let text = mem().string(ascii_address);
            match parse_nsap_address(&text, limit as usize) {
                Some(bytes) => {
                    mem().write_bytes(binary_address, &bytes);
                    Ret::U32(bytes.len() as u32)
                }
                None => Ret::U32(0),
            }
        }),
        "inet_nsap_ntoa" => handler!(|uc, args| {
            let (length, binary_address, out_address) = (args.i32(), args.u32(), args.u32());
            let byte_count = length.clamp(0, 60) as usize;
            let bytes = if binary_address != 0 && byte_count > 0 {
                mem().bytes(binary_address, byte_count).to_vec()
            } else {
                Vec::new()
            };
            let formatted = format_nsap_address(&bytes);
            let destination = if out_address != 0 {
                out_address
            } else {
                nsap_static_buffer()
            };
            let slice = formatted.as_bytes();
            let capped = if out_address == 0 {
                &slice[..slice.len().min(NSAP_TEXT_CAPACITY as usize - 1)]
            } else {
                slice
            };
            mem().write_bytes(destination, capped);
            mem().write_u8(destination + capped.len() as u32, 0);
            Ret::U32(destination)
        }),
        "ether_aton_r" => handler!(|uc, args| {
            let (ascii_address, out_address) = (args.u32(), args.u32());
            if ascii_address == 0 || out_address == 0 {
                return Ret::U32(0);
            }
            let text = mem().string(ascii_address);
            match parse_ethernet_address(&text) {
                Some(octets) => {
                    mem().write_bytes(out_address, &octets);
                    Ret::U32(out_address)
                }
                None => Ret::U32(0),
            }
        }),
        "ether_aton" => handler!(|uc, args| {
            let ascii_address = args.u32();
            if ascii_address == 0 {
                return Ret::U32(0);
            }
            let text = mem().string(ascii_address);
            match parse_ethernet_address(&text) {
                Some(octets) => {
                    let target = ether_aton_static_buffer();
                    mem().write_bytes(target, &octets);
                    Ret::U32(target)
                }
                None => Ret::U32(0),
            }
        }),
        "ether_ntoa_r" => handler!(|uc, args| {
            let (address, out_address) = (args.u32(), args.u32());
            if address == 0 || out_address == 0 {
                return Ret::U32(0);
            }
            let text = format_ethernet_address(address);
            mem().write_bytes(out_address, text.as_bytes());
            mem().write_u8(out_address + text.len() as u32, 0);
            Ret::U32(out_address)
        }),
        "ether_ntoa" => handler!(|uc, args| {
            let address = args.u32();
            if address == 0 {
                return Ret::U32(0);
            }
            let text = format_ethernet_address(address);
            let target = ether_ntoa_static_buffer();
            mem().write_bytes(target, text.as_bytes());
            mem().write_u8(target + text.len() as u32, 0);
            Ret::U32(target)
        }),
        _ => None,
    }
}

fn parse_bsd_part(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (radix, digits) = if let Some(rest) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        (16, rest)
    } else if part.starts_with('0') && part.len() > 1 {
        (8, &part[1..])
    } else {
        (10, part)
    };
    if digits.is_empty() {
        return None;
    }
    let mut total = 0u64;
    for byte in digits.bytes() {
        let digit = match byte {
            b'0'..=b'9' => (byte - b'0') as u64,
            b'a'..=b'f' => (byte - b'a' + 10) as u64,
            b'A'..=b'F' => (byte - b'A' + 10) as u64,
            _ => return None,
        };
        if digit >= radix {
            return None;
        }
        total = total.checked_mul(radix)?.checked_add(digit)?;
        if total > u64::from(u32::MAX) {
            return None;
        }
    }
    Some(total)
}

fn parse_ipv4_bsd(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in parts {
        numbers.push(parse_bsd_part(part)?);
    }
    match numbers.as_slice() {
        [first] => Some(*first as u32),
        [first, second] if *first <= 0xFF && *second <= 0xFF_FFFF => Some(((*first as u32) << 24) | (*second as u32)),
        [first, second, third] if *first <= 0xFF && *second <= 0xFF && *third <= 0xFFFF => {
            Some(((*first as u32) << 24) | ((*second as u32) << 16) | (*third as u32))
        }
        [first, second, third, fourth] if *first <= 0xFF && *second <= 0xFF && *third <= 0xFF && *fourth <= 0xFF => {
            Some(((*first as u32) << 24) | ((*second as u32) << 16) | ((*third as u32) << 8) | (*fourth as u32))
        }
        _ => None,
    }
}

fn parse_ipv4_network(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut value = 0u32;
    for part in parts {
        let octet = parse_bsd_part(part)?;
        if octet > 0xFF {
            return None;
        }
        value = (value << 8) | (octet as u32);
    }
    Some(value)
}

fn parse_nsap_address(text: &str, max_length: usize) -> Option<Vec<u8>> {
    let body = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    let mut bytes = Vec::new();
    let mut high_nibble: Option<u8> = None;
    for byte in body.bytes() {
        if matches!(byte, b'.' | b'+' | b'/') {
            continue;
        }
        let nibble = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return None,
        };
        if let Some(high) = high_nibble.take() {
            if bytes.len() >= max_length {
                return None;
            }
            bytes.push((high << 4) | nibble);
        } else {
            high_nibble = Some(nibble);
        }
    }
    if high_nibble.is_some() {
        return None;
    }
    Some(bytes)
}

fn format_nsap_address(bytes: &[u8]) -> String {
    let mut output = String::from("0x");
    for (i, &byte) in bytes.iter().enumerate() {
        if i > 0 && (i % 2 == 1) {
            output.push('.');
        }
        output.push_str(&format!("{byte:02X}"));
    }
    output
}

fn parse_ethernet_address(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut octets = [0u8; 6];
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 2 {
            return None;
        }
        octets[i] = u8::from_str_radix(part, 16).ok()?;
    }
    Some(octets)
}

fn format_ethernet_address(address: u32) -> String {
    let memory = mem();
    let bytes = memory.bytes(address, 6);
    format!(
        "{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    )
}

fn ether_aton_static_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.ether_aton_buffer == 0 {
        let allocated = runtime.misc_alloc(8, 1);
        runtime.state.ether_aton_buffer = allocated;
    }
    runtime.state.ether_aton_buffer
}

fn ether_ntoa_static_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.ether_ntoa_buffer == 0 {
        let allocated = runtime.misc_alloc(ETHER_TEXT_CAPACITY, 1);
        runtime.state.ether_ntoa_buffer = allocated;
    }
    runtime.state.ether_ntoa_buffer
}

fn nsap_static_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.nsap_buffer == 0 {
        let allocated = runtime.misc_alloc(NSAP_TEXT_CAPACITY, 1);
        runtime.state.nsap_buffer = allocated;
    }
    runtime.state.nsap_buffer
}

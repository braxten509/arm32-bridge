//! DNS name validation predicates, query matchers, host aliases, and Android netd cache hooks.
//!
//! Used by `super::sockets::handler`. Uses `super::dns_packets::decode_wire_name`,
//! `super::dns_resolver` nameserver state, and `crate::engine::runtime`.
//!
//! Implements `__res_hnok`, `__res_dnok`, `__res_ownok`, `__res_mailok`, `__hostalias`,
//! `__res_hostalias`, `__res_isourserver`, `__res_nameinquery`, `__res_queriesmatch`,
//! `__res_send_setqhook`, `__res_send_setrhook`, and `_resolv_*_for_net`.
//!
//! Main parts, in order: constants, `handler` dispatch, domain-name validators, host-alias
//! lookup, question matching, and per-network nameserver configuration.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use super::dns_packets::decode_wire_name;
use super::dns_resolver::{active_nameservers_and_domains, resolver_config, DNS_HEADER_BYTES, DNS_PORT};
use crate::engine::runtime::{self, call_guest, mem, shared, ArgSource, Handler, Ret, Uc};
use crate::handler;

const HOSTALIAS_CAPACITY: u32 = 256;
const MAX_HOOK_ITERATIONS: usize = 42;
const HOOK_GO_AHEAD: u32 = 0;
const HOOK_NEXT_SERVER: u32 = 1;
const HOOK_MODIFIED: u32 = 2;
const HOOK_DONE: u32 = 3;

pub(super) enum HookOutcome {
    Continue(u32, i32),
    NextServer,
    Done(i32),
    Error,
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__res_hnok" => handler!(|uc, args| {
            let name = args.u32();
            Ret::U32(u32::from(name != 0 && is_valid_hostname(&mem().string(name))))
        }),
        "__res_dnok" => handler!(|uc, args| {
            let name = args.u32();
            Ret::U32(u32::from(name != 0 && is_valid_domain_name(&mem().string(name))))
        }),
        "__res_ownok" => handler!(|uc, args| {
            let name = args.u32();
            Ret::U32(u32::from(name != 0 && is_valid_owner_name(&mem().string(name))))
        }),
        "__res_mailok" => handler!(|uc, args| {
            let name = args.u32();
            Ret::U32(u32::from(name != 0 && is_valid_mail_name(&mem().string(name))))
        }),
        "__hostalias" => handler!(|uc, args| {
            let name_address = args.u32();
            let destination = hostalias_static_buffer();
            Ret::U32(lookup_host_alias(name_address, destination, HOSTALIAS_CAPACITY))
        }),
        "__res_hostalias" => handler!(|uc, args| {
            let (_state_address, name_address, destination, max_length) =
                (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(lookup_host_alias(name_address, destination, max_length))
        }),
        "__res_isourserver" => handler!(|uc, args| Ret::U32(u32::from(matches_our_server(args.u32())))),
        "__res_nameinquery" => handler!(|uc, args| {
            let (name_address, kind, class, start, end) = (args.u32(), args.i32(), args.i32(), args.u32(), args.u32());
            Ret::U32(name_in_query(name_address, kind, class, start, end) as u32)
        }),
        "__res_queriesmatch" => handler!(|uc, args| {
            let (first_start, first_end, second_start, second_end) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(queries_match(first_start, first_end, second_start, second_end) as u32)
        }),
        "__res_send_setqhook" => handler!(|uc, args| {
            shared().state.res_qhook = args.u32();
            Ret::Void
        }),
        "__res_send_setrhook" => handler!(|uc, args| {
            shared().state.res_rhook = args.u32();
            Ret::Void
        }),
        "_resolv_set_nameservers_for_net" => handler!(|uc, args| {
            let (net_id, servers_address, server_count, domains_address, _parameters) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            set_network_nameservers(net_id, servers_address, server_count, domains_address);
            Ret::U32(0)
        }),
        "_resolv_flush_cache_for_net" => handler!(|uc, args| Ret::Void),
        "_resolv_delete_cache_for_net" => handler!(|uc, args| {
            let net_id = args.u32();
            let mut config = resolver_config().lock().unwrap_or_else(|poison| poison.into_inner());
            config.net_nameservers.remove(&net_id);
            config.net_domains.remove(&net_id);
            Ret::Void
        }),
        _ => None,
    }
}

fn is_valid_hostname(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    if trimmed.is_empty() {
        return true;
    }
    for label in trimmed.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
            return false;
        }
    }
    true
}

fn is_valid_domain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name.bytes().all(|byte| (0x21..=0x7E).contains(&byte))
}

fn is_valid_owner_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    if trimmed.is_empty() {
        return true;
    }
    for (i, label) in trimmed.split('.').enumerate() {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if i == 0 && label == "*" {
            continue;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return false;
        }
    }
    true
}

fn is_valid_mail_name(name: &str) -> bool {
    let Some((local, host)) = name.split_once('.') else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 63
        && local.bytes().all(|byte| (0x21..=0x7E).contains(&byte))
        && is_valid_hostname(host)
}

fn lookup_host_alias(name_address: u32, destination: u32, max_length: u32) -> u32 {
    if name_address == 0 || destination == 0 || max_length == 0 {
        return 0;
    }
    let name = mem().string(name_address);
    if name.is_empty() || name.contains('.') {
        return 0;
    }
    let Ok(path) = std::env::var("HOSTALIASES") else {
        return 0;
    };
    let Ok(contents) = std::fs::read_to_string(path) else {
        return 0;
    };
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(alias), Some(target)) = (parts.next(), parts.next()) {
            if alias.eq_ignore_ascii_case(&name) {
                let bytes = target.as_bytes();
                let copy_len = bytes.len().min(max_length as usize - 1);
                mem().write_bytes(destination, &bytes[..copy_len]);
                mem().write_u8(destination + copy_len as u32, 0);
                return destination;
            }
        }
    }
    0
}

fn matches_our_server(address: u32) -> bool {
    if address == 0 {
        return false;
    }
    let memory = mem();
    let family = memory.read_u16(address);
    if i32::from(family) != libc::AF_INET {
        return false;
    }
    let port = u16::from_be(memory.read_u16(address + 2));
    if port != 0 && port != DNS_PORT {
        return false;
    }
    let raw = memory.bytes(address + 4, 4);
    let queried = IpAddr::V4(Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]));
    let (servers, _) = active_nameservers_and_domains();
    servers.contains(&queried)
}

fn parse_questions(packet: &[u8]) -> Option<Vec<(String, u16, u16)>> {
    if packet.len() < DNS_HEADER_BYTES {
        return None;
    }
    let count = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let mut offset = DNS_HEADER_BYTES;
    let mut questions = Vec::with_capacity(count);
    for _ in 0..count {
        let (name, consumed) = decode_wire_name(packet, offset)?;
        offset += consumed;
        if offset + 4 > packet.len() {
            return None;
        }
        let qtype = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
        let qclass = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]);
        offset += 4;
        questions.push((name, qtype, qclass));
    }
    Some(questions)
}

fn name_in_query(name_address: u32, kind: i32, class: i32, start: u32, end: u32) -> i32 {
    if name_address == 0 || start == 0 || end <= start {
        return -1;
    }
    let memory = mem();
    let target = memory.string(name_address);
    let trimmed = target.strip_suffix('.').unwrap_or(&target);
    let packet = memory.bytes(start, (end - start) as usize);
    let Some(questions) = parse_questions(packet) else {
        return -1;
    };
    let matched = questions.iter().any(|(name, qtype, qclass)| {
        name.eq_ignore_ascii_case(trimmed) && i32::from(*qtype) == kind && i32::from(*qclass) == class
    });
    i32::from(matched)
}

fn queries_match(first_start: u32, first_end: u32, second_start: u32, second_end: u32) -> i32 {
    if first_start == 0 || second_start == 0 || first_end <= first_start || second_end <= second_start {
        return -1;
    }
    let memory = mem();
    let first_packet = memory.bytes(first_start, (first_end - first_start) as usize);
    let second_packet = memory.bytes(second_start, (second_end - second_start) as usize);
    let (Some(first_questions), Some(second_questions)) =
        (parse_questions(first_packet), parse_questions(second_packet))
    else {
        return -1;
    };
    if first_questions.len() != second_questions.len() {
        return 0;
    }
    let matched = first_questions.iter().all(|(name, qtype, qclass)| {
        second_questions.iter().any(|(other_name, other_type, other_class)| {
            name.eq_ignore_ascii_case(other_name) && qtype == other_type && qclass == other_class
        })
    });
    i32::from(matched)
}

fn set_network_nameservers(net_id: u32, servers_address: u32, server_count: i32, domains_address: u32) {
    let memory = mem();
    let mut parsed_servers = Vec::new();
    if servers_address != 0 && server_count > 0 {
        for i in 0..server_count.min(16) as u32 {
            let entry = memory.read_u32(servers_address + i * 4);
            if entry != 0 {
                if let Ok(ip) = memory.string(entry).parse::<IpAddr>() {
                    parsed_servers.push(ip);
                }
            }
        }
    }
    let parsed_domains = if domains_address != 0 {
        memory
            .string(domains_address)
            .split_whitespace()
            .map(String::from)
            .collect()
    } else {
        Vec::new()
    };
    let mut config = resolver_config().lock().unwrap_or_else(|poison| poison.into_inner());
    config.net_nameservers.insert(net_id, parsed_servers);
    config.net_domains.insert(net_id, parsed_domains);
}

fn hostalias_static_buffer() -> u32 {
    let mut runtime = shared();
    if runtime.state.hostalias_buffer == 0 {
        let allocated = runtime.misc_alloc(HOSTALIAS_CAPACITY, 1);
        runtime.state.hostalias_buffer = allocated;
    }
    runtime.state.hostalias_buffer
}

/// Validates that `reply` has the same DNS header ID, QR response bit, and question as `query`.
pub(super) fn response_matches_query(query: &[u8], reply: &[u8]) -> bool {
    if query.len() < DNS_HEADER_BYTES || reply.len() < DNS_HEADER_BYTES {
        return false;
    }
    if reply[0..2] != query[0..2] || (reply[2] & 0x80) == 0 {
        return false;
    }
    let Some(query_questions) = parse_questions(query) else {
        return true;
    };
    if query_questions.is_empty() {
        return true;
    }
    let Some(reply_questions) = parse_questions(reply) else {
        return false;
    };
    query_questions.len() == reply_questions.len()
        && query_questions.iter().all(|(name, qtype, qclass)| {
            reply_questions.iter().any(|(other_name, other_type, other_class)| {
                name.eq_ignore_ascii_case(other_name) && qtype == other_type && qclass == other_class
            })
        })
}

fn write_guest_sockaddr(address: u32, target: SocketAddr) {
    let memory = mem();
    match target {
        SocketAddr::V4(v4) => {
            memory.write_u16(address, libc::AF_INET as u16);
            memory.write_u16(address + 2, v4.port().to_be());
            memory.write_bytes(address + 4, &v4.ip().octets());
            memory.write_u64(address + 8, 0);
        }
        SocketAddr::V6(v6) => {
            memory.write_u16(address, libc::AF_INET6 as u16);
            memory.write_u16(address + 2, v6.port().to_be());
            memory.write_u32(address + 4, 0);
            memory.write_bytes(address + 8, &v6.ip().octets());
            memory.write_u32(address + 24, v6.scope_id());
        }
    }
}

/// Invokes a BIND `res_send_qhook` callback with exact guest pointer-to-pointer marshaling.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_query_hook(
    uc: &mut Uc,
    hook: u32,
    target: SocketAddr,
    query_address: u32,
    query_len: i32,
    answer: u32,
    answer_len: i32,
) -> HookOutcome {
    let scratch = runtime::heap().malloc(64);
    if scratch == 0 {
        return HookOutcome::Error;
    }
    write_guest_sockaddr(scratch, target);
    let server_pointer_slot = scratch + 32;
    let query_pointer_slot = scratch + 36;
    let query_length_slot = scratch + 40;
    let response_length_slot = scratch + 44;
    let memory = mem();
    memory.write_u32(server_pointer_slot, scratch);
    memory.write_u32(query_pointer_slot, query_address);
    memory.write_u32(query_length_slot, query_len as u32);
    memory.write_u32(response_length_slot, 0);

    let mut outcome = HookOutcome::Error;
    for _ in 0..MAX_HOOK_ITERATIONS {
        let Ok(action) = call_guest(
            uc,
            hook,
            &[
                server_pointer_slot,
                query_pointer_slot,
                query_length_slot,
                answer,
                answer_len as u32,
                response_length_slot,
            ],
        ) else {
            break;
        };
        match action as u32 {
            HOOK_MODIFIED => continue,
            HOOK_GO_AHEAD => {
                let updated_query = memory.read_u32(query_pointer_slot);
                let updated_len = memory.read_u32(query_length_slot) as i32;
                outcome = HookOutcome::Continue(updated_query, updated_len);
                break;
            }
            HOOK_NEXT_SERVER => {
                outcome = HookOutcome::NextServer;
                break;
            }
            HOOK_DONE => {
                outcome = HookOutcome::Done(memory.read_u32(response_length_slot) as i32);
                break;
            }
            _ => {
                outcome = HookOutcome::Error;
                break;
            }
        }
    }
    runtime::heap().free(scratch);
    outcome
}

/// Invokes a BIND `res_send_rhook` callback and honors updated response length and action.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_response_hook(
    uc: &mut Uc,
    hook: u32,
    target: SocketAddr,
    query_address: u32,
    query_len: i32,
    answer: u32,
    answer_len: i32,
    reply_len: i32,
) -> HookOutcome {
    let scratch = runtime::heap().malloc(48);
    if scratch == 0 {
        return HookOutcome::Error;
    }
    write_guest_sockaddr(scratch, target);
    let response_length_slot = scratch + 32;
    let memory = mem();
    memory.write_u32(response_length_slot, reply_len as u32);

    let mut outcome = HookOutcome::Error;
    for _ in 0..MAX_HOOK_ITERATIONS {
        let Ok(action) = call_guest(
            uc,
            hook,
            &[
                scratch,
                query_address,
                query_len as u32,
                answer,
                answer_len as u32,
                response_length_slot,
            ],
        ) else {
            break;
        };
        match action as u32 {
            HOOK_MODIFIED => continue,
            HOOK_GO_AHEAD | HOOK_DONE => {
                outcome = HookOutcome::Done(memory.read_u32(response_length_slot) as i32);
                break;
            }
            HOOK_NEXT_SERVER => {
                outcome = HookOutcome::NextServer;
                break;
            }
            _ => {
                outcome = HookOutcome::Error;
                break;
            }
        }
    }
    runtime::heap().free(scratch);
    outcome
}

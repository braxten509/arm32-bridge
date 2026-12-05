//! POSIX/Bionic DNS resolver state initialization, query builder, and UDP/TCP transport.
//!
//! Used by `super::sockets::handler` and `super::dns_checks`. Uses `super::dns_packets` wire
//! encoders and `crate::engine::runtime`.
//!
//! Implements `res_init`/`__res_ninit`, `__res_close`/`__res_nclose`, `res_mkquery`/
//! `__res_nmkquery`, `__res_send`/`__res_nsend`, `res_query`/`__res_nquery`,
//! `__res_querydomain`/`__res_nquerydomain`, and `res_search`/`__res_nsearch`.
//!
//! Main parts, in order: resolver configuration store, `handler` dispatch, query builder,
//! UDP/TCP exchange, and query/search drivers.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::dns_checks::{response_matches_query, run_query_hook, run_response_hook, HookOutcome};
use super::dns_packets::encode_wire_name;
use crate::engine::runtime::{self, mem, shared, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

const RESOLVER_DEFAULT_OPTIONS: u32 = 0x02C1;
const RESOLVER_USE_TCP: u32 = 0x0008;
const RESOLVER_IGNORE_TRUNCATED: u32 = 0x0020;
const RESOLVER_RECURSE: u32 = 0x0040;
const HOST_NOT_FOUND: i32 = 1;
const TRY_AGAIN: i32 = 2;
const NO_RECOVERY: i32 = 3;
const NO_DATA: i32 = 4;
pub(super) const DNS_PORT: u16 = 53;
pub(super) const DNS_HEADER_BYTES: usize = 12;

static NEXT_QUERY_ID: AtomicU16 = AtomicU16::new(0x1234);

#[derive(Default)]
pub(super) struct ResolverConfig {
    pub(super) net_nameservers: HashMap<u32, Vec<IpAddr>>,
    pub(super) net_domains: HashMap<u32, Vec<String>>,
    pub(super) default_nameservers: Vec<IpAddr>,
    pub(super) default_domains: Vec<String>,
    pub(super) initialized: bool,
}

pub(super) fn resolver_config() -> &'static Mutex<ResolverConfig> {
    static CONFIG: OnceLock<Mutex<ResolverConfig>> = OnceLock::new();
    CONFIG.get_or_init(|| Mutex::new(ResolverConfig::default()))
}

pub(super) fn active_nameservers_and_domains() -> (Vec<IpAddr>, Vec<String>) {
    let mut config = resolver_config().lock().unwrap_or_else(|poison| poison.into_inner());
    if !config.initialized {
        let (servers, domains) = load_system_resolver_config();
        config.default_nameservers = servers;
        config.default_domains = domains;
        config.initialized = true;
    }
    let servers = config
        .net_nameservers
        .values()
        .find(|list| !list.is_empty())
        .cloned()
        .unwrap_or_else(|| config.default_nameservers.clone());
    let domains = config
        .net_domains
        .values()
        .find(|list| !list.is_empty())
        .cloned()
        .unwrap_or_else(|| config.default_domains.clone());
    (servers, domains)
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "res_init" => handler!(|uc, args| {
            init_resolver_state(0);
            Ret::U32(0)
        }),
        "__res_ninit" => handler!(|uc, args| {
            init_resolver_state(args.u32());
            Ret::U32(0)
        }),
        "__res_close" | "__res_nclose" => handler!(|uc, args| Ret::Void),
        "res_mkquery" => handler!(|uc, args| {
            let (opcode, domain_name, class, kind, data, data_len, _new_record, buffer, buffer_len) = (
                args.i32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.i32(),
            );
            Ret::U32(build_dns_query(0, opcode, domain_name, class, kind, data, data_len, buffer, buffer_len) as u32)
        }),
        "__res_nmkquery" => handler!(|uc, args| {
            let (state_address, opcode, domain_name, class, kind, data, data_len, _new_record, buffer, buffer_len) = (
                args.u32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.i32(),
            );
            Ret::U32(build_dns_query(
                state_address,
                opcode,
                domain_name,
                class,
                kind,
                data,
                data_len,
                buffer,
                buffer_len,
            ) as u32)
        }),
        "__res_send" => handler!(|uc, args| {
            let (message, message_len, answer, answer_len) = (args.u32(), args.i32(), args.u32(), args.i32());
            Ret::U32(send_dns_query(uc, 0, message, message_len, answer, answer_len) as u32)
        }),
        "__res_nsend" => handler!(|uc, args| {
            let (state_address, message, message_len, answer, answer_len) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.i32());
            Ret::U32(send_dns_query(uc, state_address, message, message_len, answer, answer_len) as u32)
        }),
        "res_query" => handler!(|uc, args| {
            let (domain_name, class, kind, answer, answer_len) =
                (args.u32(), args.i32(), args.i32(), args.u32(), args.i32());
            Ret::U32(run_dns_query(uc, 0, domain_name, class, kind, answer, answer_len) as u32)
        }),
        "__res_nquery" => handler!(|uc, args| {
            let (state_address, domain_name, class, kind, answer, answer_len) =
                (args.u32(), args.u32(), args.i32(), args.i32(), args.u32(), args.i32());
            Ret::U32(run_dns_query(uc, state_address, domain_name, class, kind, answer, answer_len) as u32)
        }),
        "__res_querydomain" => handler!(|uc, args| {
            let (name_address, domain_address, class, kind, answer, answer_len) =
                (args.u32(), args.u32(), args.i32(), args.i32(), args.u32(), args.i32());
            Ret::U32(run_query_domain(uc, 0, name_address, domain_address, class, kind, answer, answer_len) as u32)
        }),
        "__res_nquerydomain" => handler!(|uc, args| {
            let (state_address, name_address, domain_address, class, kind, answer, answer_len) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.i32(),
                args.i32(),
                args.u32(),
                args.i32(),
            );
            Ret::U32(run_query_domain(
                uc,
                state_address,
                name_address,
                domain_address,
                class,
                kind,
                answer,
                answer_len,
            ) as u32)
        }),
        "res_search" => handler!(|uc, args| {
            let (domain_name, class, kind, answer, answer_len) =
                (args.u32(), args.i32(), args.i32(), args.u32(), args.i32());
            Ret::U32(run_dns_search(uc, 0, domain_name, class, kind, answer, answer_len) as u32)
        }),
        "__res_nsearch" => handler!(|uc, args| {
            let (state_address, domain_name, class, kind, answer, answer_len) =
                (args.u32(), args.u32(), args.i32(), args.i32(), args.u32(), args.i32());
            Ret::U32(run_dns_search(uc, state_address, domain_name, class, kind, answer, answer_len) as u32)
        }),
        _ => None,
    }
}

fn load_system_resolver_config() -> (Vec<IpAddr>, Vec<String>) {
    let mut servers = Vec::new();
    let mut domains = Vec::new();
    if let Ok(contents) = std::fs::read_to_string("/etc/resolv.conf") {
        for line in contents.lines() {
            let stripped = line.split(['#', ';']).next().unwrap_or("").trim();
            let mut parts = stripped.split_whitespace();
            match parts.next() {
                Some("nameserver") => {
                    if let Some(ip_text) = parts.next() {
                        if let Ok(ip) = ip_text.parse::<IpAddr>() {
                            servers.push(ip);
                        }
                    }
                }
                Some("search" | "domain") => {
                    for domain in parts {
                        domains.push(domain.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    #[cfg(target_os = "android")]
    if servers.is_empty() {
        for key in ["net.dns1", "net.dns2", "net.dns3", "net.dns4"] {
            if let Some(value) = crate::translator::property(key) {
                if let Ok(ip) = value.trim().parse::<IpAddr>() {
                    servers.push(ip);
                }
            }
        }
    }
    if servers.is_empty() {
        servers.push(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    }
    (servers, domains)
}

fn init_resolver_state(state_address: u32) {
    let (servers, domains) = load_system_resolver_config();
    {
        let mut config = resolver_config().lock().unwrap_or_else(|poison| poison.into_inner());
        config.default_nameservers = servers.clone();
        config.default_domains = domains;
        config.initialized = true;
    }
    if state_address == 0 {
        return;
    }
    let memory = mem();
    memory.write_u32(state_address, 5);
    memory.write_u32(state_address + 4, 4);
    memory.write_u32(state_address + 8, RESOLVER_DEFAULT_OPTIONS);
    let ipv4_servers: Vec<Ipv4Addr> = servers
        .iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(v4) => Some(*v4),
            IpAddr::V6(_) => None,
        })
        .take(3)
        .collect();
    memory.write_u32(state_address + 12, ipv4_servers.len() as u32);
    for (i, address) in ipv4_servers.iter().enumerate() {
        let slot = state_address + 16 + i as u32 * 16;
        memory.write_u16(slot, libc::AF_INET as u16);
        memory.write_u16(slot + 2, DNS_PORT.to_be());
        memory.write_bytes(slot + 4, &address.octets());
        memory.write_u64(slot + 8, 0);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_dns_query(
    state_address: u32,
    opcode: i32,
    domain_name: u32,
    class: i32,
    kind: i32,
    data: u32,
    data_len: i32,
    buffer: u32,
    buffer_len: i32,
) -> i32 {
    if buffer == 0 || buffer_len < DNS_HEADER_BYTES as i32 {
        return -1;
    }
    let options = if state_address != 0 {
        let value = mem().read_u32(state_address + 8);
        if value != 0 {
            value
        } else {
            RESOLVER_DEFAULT_OPTIONS
        }
    } else {
        RESOLVER_DEFAULT_OPTIONS
    };
    let name_text = if domain_name != 0 {
        mem().string(domain_name)
    } else {
        String::new()
    };
    let Some(wire_name) = encode_wire_name(&name_text) else {
        return -1;
    };
    let id = NEXT_QUERY_ID.fetch_add(1, Ordering::Relaxed);
    let rd_bit = u16::from((options & RESOLVER_RECURSE) != 0) << 8;
    let flags = (((opcode as u16) & 0xF) << 11) | rd_bit;
    let mut packet = Vec::with_capacity(DNS_HEADER_BYTES + wire_name.len() + 4);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&flags.to_be_bytes());
    if opcode == 0 || opcode == 4 {
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(&wire_name);
        packet.extend_from_slice(&(kind as u16).to_be_bytes());
        packet.extend_from_slice(&(class as u16).to_be_bytes());
    } else if opcode == 1 {
        let extra_len = data_len.max(0) as usize;
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.push(0);
        packet.extend_from_slice(&(kind as u16).to_be_bytes());
        packet.extend_from_slice(&(class as u16).to_be_bytes());
        packet.extend_from_slice(&0u32.to_be_bytes());
        packet.extend_from_slice(&(extra_len as u16).to_be_bytes());
        if extra_len > 0 && data != 0 {
            let memory = mem();
            packet.extend_from_slice(memory.bytes(data, extra_len));
        }
    } else {
        return -1;
    }
    if packet.len() > buffer_len as usize {
        return -1;
    }
    mem().write_bytes(buffer, &packet);
    packet.len() as i32
}

fn send_dns_query(
    uc: &mut Uc,
    state_address: u32,
    message: u32,
    message_len: i32,
    answer: u32,
    answer_len: i32,
) -> i32 {
    if message == 0 || answer == 0 || message_len < DNS_HEADER_BYTES as i32 || answer_len < DNS_HEADER_BYTES as i32 {
        mem().write_u32(uc.get_data().errno_slot, runtime::guest_errno(libc::EINVAL) as u32);
        return -1;
    }
    let options = if state_address != 0 {
        let value = mem().read_u32(state_address + 8);
        if value != 0 {
            value
        } else {
            RESOLVER_DEFAULT_OPTIONS
        }
    } else {
        RESOLVER_DEFAULT_OPTIONS
    };
    let servers = resolver_targets_for_state(state_address);
    let use_tcp = (options & RESOLVER_USE_TCP) != 0;
    let ignore_truncation = (options & RESOLVER_IGNORE_TRUNCATED) != 0;
    let qhook = shared().state.res_qhook;
    let rhook = shared().state.res_rhook;
    let mut last_error = libc::ETIMEDOUT;

    for target in servers {
        let mut active_message = message;
        let mut active_length = message_len;
        if qhook != 0 {
            match run_query_hook(uc, qhook, target, active_message, active_length, answer, answer_len) {
                HookOutcome::Continue(updated_message, updated_len) => {
                    active_message = updated_message;
                    active_length = updated_len;
                }
                HookOutcome::NextServer => continue,
                HookOutcome::Done(done_len) => return done_len,
                HookOutcome::Error => return -1,
            }
        }
        if active_message == 0 || active_length < DNS_HEADER_BYTES as i32 {
            mem().write_u32(uc.get_data().errno_slot, runtime::guest_errno(libc::EINVAL) as u32);
            return -1;
        }
        let query_bytes = mem().bytes(active_message, active_length as usize).to_vec();
        let response = without_gil(move || exchange_single_server(target, &query_bytes, use_tcp, ignore_truncation));
        match response {
            Ok(reply) => {
                let copy_len = reply.len().min(answer_len as usize);
                mem().write_bytes(answer, &reply[..copy_len]);
                let reply_len = reply.len() as i32;
                if rhook != 0 {
                    match run_response_hook(
                        uc,
                        rhook,
                        target,
                        active_message,
                        active_length,
                        answer,
                        answer_len,
                        reply_len,
                    ) {
                        HookOutcome::Done(updated_len) | HookOutcome::Continue(_, updated_len) => return updated_len,
                        HookOutcome::NextServer => continue,
                        HookOutcome::Error => return -1,
                    }
                }
                return reply_len;
            }
            Err(error) => last_error = error,
        }
    }
    mem().write_u32(uc.get_data().errno_slot, runtime::guest_errno(last_error) as u32);
    -1
}

fn resolver_targets_for_state(state_address: u32) -> Vec<SocketAddr> {
    if state_address != 0 {
        let memory = mem();
        let count = memory.read_u32(state_address + 12) as i32;
        if (1..=3).contains(&count) {
            let mut configured = Vec::new();
            for i in 0..count as u32 {
                let slot = state_address + 16 + i * 16;
                let family = i32::from(memory.read_u16(slot));
                if family == libc::AF_INET {
                    let port = u16::from_be(memory.read_u16(slot + 2));
                    let raw = memory.bytes(slot + 4, 4);
                    let ip = IpAddr::V4(Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]));
                    configured.push(SocketAddr::new(ip, if port == 0 { DNS_PORT } else { port }));
                }
            }
            if !configured.is_empty() {
                return configured;
            }
        }
    }
    let (servers, _) = active_nameservers_and_domains();
    servers.into_iter().map(|ip| SocketAddr::new(ip, DNS_PORT)).collect()
}

fn exchange_single_server(
    target: SocketAddr,
    query: &[u8],
    use_tcp: bool,
    ignore_truncation: bool,
) -> Result<Vec<u8>, i32> {
    if !use_tcp {
        if let Ok(reply) = exchange_udp(target, query) {
            let truncated = reply.len() >= 3 && (reply[2] & 0x02) != 0;
            if !truncated || ignore_truncation {
                return Ok(reply);
            }
        }
    }
    exchange_tcp(target, query)
}

fn exchange_udp(target: SocketAddr, query: &[u8]) -> Result<Vec<u8>, i32> {
    let bind_address = match target {
        SocketAddr::V4(_) => "0.0.0.0:0",
        SocketAddr::V6(_) => "[::]:0",
    };
    let socket = UdpSocket::bind(bind_address).map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    socket
        .connect(target)
        .map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
    socket
        .send(query)
        .map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    let mut buffer = vec![0u8; 4096];
    for _ in 0..4 {
        let received = socket
            .recv(&mut buffer)
            .map_err(|error| error.raw_os_error().unwrap_or(libc::ETIMEDOUT))?;
        if response_matches_query(query, &buffer[..received]) {
            buffer.truncate(received);
            return Ok(buffer);
        }
    }
    Err(libc::EIO)
}

fn exchange_tcp(target: SocketAddr, query: &[u8]) -> Result<Vec<u8>, i32> {
    let mut stream = TcpStream::connect_timeout(&target, Duration::from_secs(2))
        .map_err(|error| error.raw_os_error().unwrap_or(libc::ETIMEDOUT))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let length_prefix = (query.len() as u16).to_be_bytes();
    stream
        .write_all(&length_prefix)
        .and_then(|_| stream.write_all(query))
        .map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    let mut reply_prefix = [0u8; 2];
    stream
        .read_exact(&mut reply_prefix)
        .map_err(|error| error.raw_os_error().unwrap_or(libc::ETIMEDOUT))?;
    let reply_len = usize::from(u16::from_be_bytes(reply_prefix));
    let mut reply = vec![0u8; reply_len];
    stream
        .read_exact(&mut reply)
        .map_err(|error| error.raw_os_error().unwrap_or(libc::ETIMEDOUT))?;
    if response_matches_query(query, &reply) {
        Ok(reply)
    } else {
        Err(libc::EIO)
    }
}

fn set_thread_h_errno(uc: &Uc, code: i32) {
    mem().write_u32(uc.get_data().errno_slot + runtime::H_ERRNO_OFFSET, code as u32);
}

fn run_dns_query(
    uc: &mut Uc,
    state_address: u32,
    domain_name: u32,
    class: i32,
    kind: i32,
    answer: u32,
    answer_len: i32,
) -> i32 {
    if domain_name == 0 || answer == 0 || answer_len < DNS_HEADER_BYTES as i32 {
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let query_buffer = runtime::heap().malloc(512);
    if query_buffer == 0 {
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let query_len = build_dns_query(state_address, 0, domain_name, class, kind, 0, 0, query_buffer, 512);
    if query_len < 0 {
        runtime::heap().free(query_buffer);
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let reply_len = send_dns_query(uc, state_address, query_buffer, query_len, answer, answer_len);
    runtime::heap().free(query_buffer);
    if reply_len < DNS_HEADER_BYTES as i32 {
        set_thread_h_errno(uc, TRY_AGAIN);
        return -1;
    }
    let memory = mem();
    let header = memory.bytes(answer, DNS_HEADER_BYTES);
    let rcode = header[3] & 0x0F;
    let ancount = u16::from_be_bytes([header[6], header[7]]);
    if rcode != 0 || ancount == 0 {
        let code = match rcode {
            3 => HOST_NOT_FOUND,
            0 => NO_DATA,
            2 => TRY_AGAIN,
            _ => NO_RECOVERY,
        };
        set_thread_h_errno(uc, code);
        return -1;
    }
    reply_len
}

#[allow(clippy::too_many_arguments)]
fn run_query_domain(
    uc: &mut Uc,
    state_address: u32,
    name_address: u32,
    domain_address: u32,
    class: i32,
    kind: i32,
    answer: u32,
    answer_len: i32,
) -> i32 {
    if name_address == 0 {
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let base = mem().string(name_address);
    let combined = if domain_address == 0 {
        base
    } else {
        let domain = mem().string(domain_address);
        if domain.is_empty() || base.ends_with('.') {
            base
        } else {
            format!("{base}.{domain}")
        }
    };
    let guest_name = runtime::heap().strdup(combined.as_bytes());
    if guest_name == 0 {
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let result = run_dns_query(uc, state_address, guest_name, class, kind, answer, answer_len);
    runtime::heap().free(guest_name);
    result
}

fn run_dns_search(
    uc: &mut Uc,
    state_address: u32,
    domain_name: u32,
    class: i32,
    kind: i32,
    answer: u32,
    answer_len: i32,
) -> i32 {
    if domain_name == 0 {
        set_thread_h_errno(uc, NO_RECOVERY);
        return -1;
    }
    let raw = mem().string(domain_name);
    if raw.ends_with('.') || raw.contains('.') {
        let direct = run_dns_query(uc, state_address, domain_name, class, kind, answer, answer_len);
        if direct >= 0 {
            return direct;
        }
        if raw.ends_with('.') {
            return -1;
        }
    }
    let (_, domains) = active_nameservers_and_domains();
    for domain in domains {
        let candidate = format!("{raw}.{domain}");
        let guest_name = runtime::heap().strdup(candidate.as_bytes());
        if guest_name == 0 {
            continue;
        }
        let result = run_dns_query(uc, state_address, guest_name, class, kind, answer, answer_len);
        runtime::heap().free(guest_name);
        if result >= 0 {
            return result;
        }
    }
    if !raw.contains('.') {
        return run_dns_query(uc, state_address, domain_name, class, kind, answer, answer_len);
    }
    -1
}

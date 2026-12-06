//! GrapheneOS-safe offline POSIX socket and synthetic DNS helpers for 32-bit Android guests.
//!
//! Used by `sockets.rs`, `dns_resolver.rs`, and `libc_calls/files_directories.rs` when the shared
//! offline engine is in `Offline` mode. Delegates all socketpair allocation, synthetic `198.18.x.y`
//! DNS mapping, `SO_ERROR` tracking, and HTTP/1.1 streaming to `gamebridge_offline::socket_http`.
//!
//! Main parts, in order: `try_socket()`, `try_connect()`, `try_getpeername()`, `try_getsockopt()`,
//! `try_setsockopt()`, `try_getaddrinfo()`, `try_gethostbyname()`, `try_dns_query()`, and close
//! / non-blocking lifecycle hooks.

use gamebridge_offline::socket_http;

use super::dns_packets::encode_wire_name;
use super::sockets::{finish, guest_addrinfo_chain, pointer};
use crate::engine::runtime::{mem, shared, Ret, Uc};

pub(super) const HOSTENT_ADDRESSES: usize = 16;
const HOSTENT_ALIASES: u32 = 20;
const HOSTENT_ADDRESS_LIST: u32 = 24;
const HOSTENT_ADDRESS_BYTES: u32 = HOSTENT_ADDRESS_LIST + (HOSTENT_ADDRESSES as u32 + 1) * 4;
const HOSTENT_NAME: u32 = HOSTENT_ADDRESS_BYTES + HOSTENT_ADDRESSES as u32 * 16;
const HOSTENT_NAME_SIZE: u32 = 256;
const DNS_CLASS_IN: i32 = 1;
const DNS_TYPE_IPV4: i32 = 1;
const HOST_NOT_FOUND_ERROR: u32 = 1;

/// Fills the shared hostent result area for IPv4 or IPv6 `addresses`; returns its `struct hostent`.
pub(super) fn write_hostent_family(name: &[u8], family: i32, address_size: usize, addresses: &[Vec<u8>]) -> u32 {
    if shared().state.hostent == 0 {
        let area = shared().misc_alloc(HOSTENT_NAME + HOSTENT_NAME_SIZE, 8);
        shared().state.hostent = area;
    }
    let base = shared().state.hostent;
    let memory = mem();
    let name = &name[..name.len().min(HOSTENT_NAME_SIZE as usize - 1)];
    memory.write_bytes(base + HOSTENT_NAME, name);
    memory.write_u8(base + HOSTENT_NAME + name.len() as u32, 0);
    memory.write_u32(base + HOSTENT_ALIASES, 0);
    let stride = address_size.min(16) as u32;
    for (i, address) in addresses.iter().take(HOSTENT_ADDRESSES).enumerate() {
        let at = base + HOSTENT_ADDRESS_BYTES + i as u32 * stride;
        memory.write_bytes(at, &address[..address.len().min(stride as usize)]);
        memory.write_u32(base + HOSTENT_ADDRESS_LIST + i as u32 * 4, at);
    }
    memory.write_u32(
        base + HOSTENT_ADDRESS_LIST + addresses.len().min(HOSTENT_ADDRESSES) as u32 * 4,
        0,
    );
    memory.write_u32(base, base + HOSTENT_NAME);
    memory.write_u32(base + 4, base + HOSTENT_ALIASES);
    memory.write_u32(base + 8, family as u32);
    memory.write_u32(base + 12, stride);
    memory.write_u32(base + 16, base + HOSTENT_ADDRESS_LIST);
    base
}

/// Fills `gethostbyname`'s shared result area for IPv4 `addresses`; returns its `struct hostent`.
pub(super) fn write_hostent(name: &[u8], addresses: &[[u8; 4]]) -> u32 {
    let list: Vec<Vec<u8>> = addresses.iter().map(|octets| octets.to_vec()).collect();
    write_hostent_family(name, libc::AF_INET, 4, &list)
}

/// Allocates a local `AF_UNIX` stream socketpair right at `socket()` time in Offline Play mode.
pub(super) fn try_socket(uc: &Uc, domain: i32, kind: i32) -> Option<Ret> {
    let descriptor = socket_http::create_offline_socket(domain, kind)?;
    Some(finish(uc, i64::from(descriptor), 0))
}

/// Connects a synthetic offline socket to our in-process HTTP/1.1 responder without `dup2`.
pub(super) fn try_connect(uc: &Uc, descriptor: i32, address: u32, length: u32) -> Option<Ret> {
    if !socket_http::is_offline_socket(descriptor) {
        return None;
    }
    let Some((ipv4, port)) = extract_guest_ipv4_port(address, length) else {
        return Some(finish(uc, -1, libc::EAFNOSUPPORT));
    };
    let outcome = socket_http::connect_offline_socket(descriptor, ipv4, port)?;
    Some(match outcome {
        Ok(code) => finish(uc, i64::from(code), 0),
        Err(error_number) => finish(uc, -1, error_number),
    })
}

/// Answers `getpeername()` on a synthetic offline socket with its `198.18.x.y:port` peer address.
pub(super) fn try_getpeername(uc: &Uc, descriptor: i32, address: u32, length: u32) -> Option<Ret> {
    let (ipv4, port) = socket_http::offline_peer_address(descriptor)?;
    if address == 0 || length == 0 {
        return Some(finish(uc, -1, libc::EFAULT));
    }
    let memory = mem();
    let capacity = memory.read_u32(length);
    let sockaddr = encode_sockaddr_in(ipv4, port);
    let copy_length = (capacity as usize).min(sockaddr.len());
    memory.write_bytes(address, &sockaddr[..copy_length]);
    memory.write_u32(length, sockaddr.len() as u32);
    Some(finish(uc, 0, 0))
}

/// Answers `getsockopt(SOL_SOCKET, SO_ERROR)` on a synthetic offline socket.
pub(super) fn try_getsockopt(
    uc: &Uc,
    descriptor: i32,
    level: i32,
    option: i32,
    value: u32,
    length: u32,
) -> Option<Ret> {
    if level == libc::SOL_SOCKET && option == libc::SO_ERROR {
        let error_code = socket_http::take_offline_socket_error(descriptor)?;
        if value != 0 {
            mem().write_u32(value, error_code as u32);
        }
        if length != 0 {
            mem().write_u32(length, 4);
        }
        return Some(finish(uc, 0, 0));
    }
    None
}

/// Ignores `IPPROTO_TCP` socket options (such as `TCP_NODELAY`) on `AF_UNIX` offline socketpairs.
pub(super) fn try_setsockopt(uc: &Uc, descriptor: i32, level: i32) -> Option<Ret> {
    if level == libc::IPPROTO_TCP && socket_http::is_offline_socket(descriptor) {
        return Some(finish(uc, 0, 0));
    }
    None
}

/// Resolves hostnames to synthetic `198.18.x.y` `addrinfo` chains during Offline Play mode.
pub(super) fn try_getaddrinfo(uc: &Uc, node: u32, service: u32, hints: u32, out: u32) -> Option<Ret> {
    if !socket_http::offline_sockets_active() || node == 0 {
        return None;
    }
    let hostname = mem().string(node);
    if hostname.is_empty() {
        return None;
    }
    let Some(ipv4) = socket_http::resolve_synthetic_host(&hostname) else {
        return Some(Ret::U32(libc::EAI_NONAME as u32));
    };
    let port = parse_service_port(service);
    let mut sockaddr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
    sockaddr.sin_port = port.to_be();
    sockaddr.sin_addr = libc::in_addr {
        s_addr: u32::from_ne_bytes(ipv4),
    };
    let socktype = if hints != 0 {
        let requested = mem().read_u32(hints + 8) as i32;
        if requested != 0 {
            requested
        } else {
            libc::SOCK_STREAM
        }
    } else {
        libc::SOCK_STREAM
    };
    let mut info: libc::addrinfo = unsafe { std::mem::zeroed() };
    info.ai_family = libc::AF_INET;
    info.ai_socktype = socktype;
    info.ai_protocol = libc::IPPROTO_TCP;
    info.ai_addrlen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    info.ai_addr = (&mut sockaddr as *mut libc::sockaddr_in).cast();
    mem().write_u32(out, guest_addrinfo_chain(&info));
    let _ = uc;
    Some(Ret::U32(0))
}

/// Resolves `gethostbyname()` to a synthetic `198.18.x.y` `hostent` during Offline Play mode.
pub(super) fn try_gethostbyname(name_pointer: u32) -> Option<Ret> {
    if !socket_http::offline_sockets_active() || name_pointer == 0 {
        return None;
    }
    let raw_name = mem().null_terminated(name_pointer).to_bytes().to_vec();
    let hostname = String::from_utf8_lossy(&raw_name);
    let Some(ipv4) = socket_http::resolve_synthetic_host(&hostname) else {
        return Some(Ret::U32(0));
    };
    Some(Ret::U32(write_hostent_family(
        &raw_name,
        libc::AF_INET,
        4,
        &[ipv4.to_vec()],
    )))
}

/// Answers `res_query` / `res_search` A-record lookups with a synthetic DNS reply packet offline.
pub(super) fn try_dns_query(
    uc: &Uc,
    domain_name: u32,
    class: i32,
    kind: i32,
    answer: u32,
    answer_len: i32,
) -> Option<i32> {
    if !socket_http::offline_sockets_active() || answer == 0 || answer_len < 32 {
        return None;
    }
    let name = mem().string(domain_name);
    let fail = || {
        mem().write_u32(
            uc.get_data().errno_slot + crate::engine::runtime::H_ERRNO_OFFSET,
            HOST_NOT_FOUND_ERROR,
        );
        Some(-1)
    };
    if class != DNS_CLASS_IN || kind != DNS_TYPE_IPV4 {
        return fail();
    }
    let Some(ipv4) = socket_http::resolve_synthetic_host(&name) else {
        return fail();
    };
    let wire_name = encode_wire_name(&name)?;
    let mut packet = Vec::with_capacity(12 + wire_name.len() + 20);
    // Header: id=0x0001, flags=0x8180 (standard response, no error), qd=1, an=1, ns=0, ar=0
    packet.extend_from_slice(&[0x00, 0x01, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00]);
    packet.extend_from_slice(&wire_name);
    packet.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // QTYPE=A, QCLASS=IN
    packet.extend_from_slice(&[0xC0, 0x0C]); // Name pointer to offset 12
    packet.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // TYPE=A, CLASS=IN
    packet.extend_from_slice(&300u32.to_be_bytes()); // TTL
    packet.extend_from_slice(&4u16.to_be_bytes()); // RDLENGTH
    packet.extend_from_slice(&ipv4);
    if packet.len() > answer_len as usize {
        return fail();
    }
    mem().write_bytes(answer, &packet);
    Some(packet.len() as i32)
}

/// Cleans up synthetic offline socket state when the guest calls `close`.
pub(in crate::android::system_calls) fn note_close(descriptor: i32) {
    socket_http::close_offline_socket(descriptor);
}

/// Shares synthetic offline socket state when `dup` or `dup2` succeeds.
pub(in crate::android::system_calls) fn note_duplicate(old_descriptor: i32, new_descriptor: i32) {
    socket_http::duplicate_offline_socket(old_descriptor, new_descriptor);
}

/// Records non-blocking flag changes from `ioctl(FIONBIO)` on a synthetic offline socket.
pub(super) fn note_fionbio(descriptor: i32, argument: u32) {
    if argument != 0 && socket_http::is_offline_socket(descriptor) {
        let nonblocking = mem().read_u32(argument) != 0;
        socket_http::set_offline_nonblocking(descriptor, nonblocking);
    }
}

fn extract_guest_ipv4_port(address: u32, length: u32) -> Option<([u8; 4], u16)> {
    let host_pointer = pointer(address);
    if host_pointer.is_null() || length < 8 {
        return None;
    }
    let family = unsafe { *(host_pointer as *const u16) } as i32;
    if family == libc::AF_INET && length >= 8 {
        let port = u16::from_be(unsafe { *(host_pointer.add(2) as *const u16) });
        let bytes = unsafe { std::slice::from_raw_parts(host_pointer.add(4), 4) };
        return Some(([bytes[0], bytes[1], bytes[2], bytes[3]], port));
    }
    if family == libc::AF_INET6 && length >= 24 {
        let port = u16::from_be(unsafe { *(host_pointer.add(2) as *const u16) });
        let bytes = unsafe { std::slice::from_raw_parts(host_pointer.add(8), 16) };
        // IPv4-mapped IPv6 address (::ffff:a.b.c.d)
        if bytes[..10] == [0; 10] && bytes[10] == 0xFF && bytes[11] == 0xFF {
            return Some(([bytes[12], bytes[13], bytes[14], bytes[15]], port));
        }
    }
    None
}

fn encode_sockaddr_in(ipv4: [u8; 4], port: u16) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0..2].copy_from_slice(&(libc::AF_INET as u16).to_ne_bytes());
    bytes[2..4].copy_from_slice(&port.to_be_bytes());
    bytes[4..8].copy_from_slice(&ipv4);
    bytes
}

fn parse_service_port(service: u32) -> u16 {
    if service == 0 {
        return 80;
    }
    let text = mem().string(service);
    if let Ok(port) = text.trim().parse::<u16>() {
        return port;
    }
    match text.trim().to_ascii_lowercase().as_str() {
        "https" => 443,
        "http" => 80,
        _ => 80,
    }
}

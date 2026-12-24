//! Apple socket lifecycle and datagram/stream I/O stand-ins.
//!
//! Used by `super::register`, `super::net_tests`, and `crate::iphone_32bit::net`. Uses
//! `super::addresses` for socket-address translation and offline checks,
//! `crate::apple_system::threads::blocking` for cancellable waits, and `crate::loader::symbols`.
//!
//! Main parts, in order: Apple message-flag table, `register`, crate-internal socket functions
//! (`socket`, `bind`, `listen`, `connect`, `accept`, names, send/receive), and private helpers.

use gamebridge_offline::{global_mode, socket_http, OfflineMode};

use super::addresses::{
    host_address, host_family, ip_part, log_once, loopback_number, on_this_device, set_errno, unreachable_error,
    write_apple_address, HostAddress, IPV6_ADDRESS_BYTES,
};
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;

const APPLE_MESSAGE_FLAGS: [(i32, i32); 9] = [
    (0x1, libc::MSG_OOB),
    (0x2, libc::MSG_PEEK),
    (0x4, libc::MSG_DONTROUTE),
    (0x8, libc::MSG_EOR),
    (0x10, libc::MSG_TRUNC),
    (0x20, libc::MSG_CTRUNC),
    (0x40, libc::MSG_WAITALL),
    (0x80, libc::MSG_DONTWAIT),
    (0x80000, libc::MSG_NOSIGNAL),
];

/// Registers socket creation, connection, naming, and send/receive stand-ins.
pub(super) fn register(registry: &mut Registry) {
    registry.function("socket", ios_socket as usize);
    registry.function("bind", ios_bind as usize);
    registry.function("connect", ios_connect as usize);
    registry.function("accept", ios_accept as usize);
    registry.function("listen", ios_listen as usize);
    registry.function("shutdown", libc::shutdown as usize);
    registry.function("getsockname", ios_getsockname as usize);
    registry.function("getpeername", ios_getpeername as usize);
    registry.function("send", ios_send as usize);
    registry.function("sendto", ios_sendto as usize);
    registry.function("recv", ios_recv as usize);
    registry.function("recvfrom", ios_recvfrom as usize);
}

pub(crate) extern "C" fn ios_socket(family: i32, kind: i32, protocol: i32) -> i32 {
    let translated_family = host_family(family);
    if let Some(descriptor) = socket_http::create_offline_socket(translated_family, kind) {
        return descriptor;
    }
    unsafe { libc::socket(translated_family, kind, protocol) }
}

/// Binds a socket while enforcing the offline loopback-only boundary.
///
/// Wildcard addresses bind to loopback so nothing off-device can reach the socket, and off-device
/// addresses return `EADDRNOTAVAIL`. Dual-stack IPv6 TCP sockets keep the wildcard address so
/// both `::1` and `127.0.0.1` clients can connect while `accept` filters peers.
pub(crate) extern "C" fn ios_bind(descriptor: i32, address: *const u8, length: u32) -> i32 {
    let Some(mut host) = (unsafe { host_address(address, length) }) else {
        return -1;
    };
    let mut keep_any = false;
    if let Some(part) = ip_part(&mut host) {
        if part.iter().all(|&byte| byte == 0) {
            keep_any = part.len() == IPV6_ADDRESS_BYTES && dual_stack_stream(descriptor);
            if !keep_any {
                part.copy_from_slice(loopback_number(part.len()));
                log_once("bind", "to any address: bound to loopback instead (offline)");
            }
        }
    }
    if !keep_any && !on_this_device(&host) {
        log_once(
            "bind",
            "to an address off this device: answered 'address not available' (offline)",
        );
        set_errno(libc::EADDRNOTAVAIL);
        return -1;
    }
    unsafe { libc::bind(descriptor, host.pointer(), host.length) }
}

pub(crate) extern "C" fn ios_listen(descriptor: i32, backlog: i32) -> i32 {
    bind_loopback_if_unbound(descriptor);
    unsafe { libc::listen(descriptor, backlog) }
}

pub(crate) extern "C" fn ios_connect(descriptor: i32, address: *const u8, length: u32) -> i32 {
    let Some(host) = (unsafe { host_address(address, length) }) else {
        return -1;
    };
    if socket_http::is_offline_socket(descriptor) {
        let Some((ipv4, port)) = extract_host_ipv4_port(&host) else {
            set_errno(libc::EAFNOSUPPORT);
            return -1;
        };
        if let Some(outcome) = socket_http::connect_offline_socket(descriptor, ipv4, port) {
            return match outcome {
                Ok(code) => code,
                Err(error_code) => {
                    set_errno(error_code);
                    -1
                }
            };
        }
    }
    if !on_this_device(&host) && global_mode() != OfflineMode::Record {
        unreachable_error("connect");
        return -1;
    }
    blocking(|| unsafe { libc::connect(descriptor, host.pointer(), host.length) })
}

pub(crate) extern "C" fn ios_accept(descriptor: i32, address: *mut u8, length: *mut u32) -> i32 {
    loop {
        let mut host = HostAddress::empty();
        let result = blocking(|| unsafe { libc::accept(descriptor, host.pointer_mut(), &mut host.length) });
        if result >= 0 && !on_this_device(&host) {
            // Never reachable offline; dropped if a peer got through anyway.
            log_once("accept", "of a peer off this device: dropped (offline)");
            unsafe { libc::close(result) };
            continue;
        }
        if result >= 0 {
            unsafe { write_apple_address(&host, address, length) };
        }
        return result;
    }
}

pub(crate) extern "C" fn ios_getsockname(descriptor: i32, address: *mut u8, length: *mut u32) -> i32 {
    let mut host = HostAddress::empty();
    let result = unsafe { libc::getsockname(descriptor, host.pointer_mut(), &mut host.length) };
    if result == 0 {
        unsafe { write_apple_address(&host, address, length) };
    }
    result
}

pub(crate) extern "C" fn ios_getpeername(descriptor: i32, address: *mut u8, length: *mut u32) -> i32 {
    if let Some((ipv4, port)) = socket_http::offline_peer_address(descriptor) {
        let mut host = HostAddress::empty();
        let mut sockaddr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
        sockaddr.sin_port = port.to_be();
        sockaddr.sin_addr = libc::in_addr {
            s_addr: u32::from_ne_bytes(ipv4),
        };
        let size = std::mem::size_of::<libc::sockaddr_in>();
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&sockaddr as *const libc::sockaddr_in).cast::<u8>(),
                host.pointer_mut().cast::<u8>(),
                size,
            );
        }
        host.length = size as u32;
        unsafe { write_apple_address(&host, address, length) };
        return 0;
    }
    let mut host = HostAddress::empty();
    let result = unsafe { libc::getpeername(descriptor, host.pointer_mut(), &mut host.length) };
    if result == 0 {
        unsafe { write_apple_address(&host, address, length) };
    }
    result
}

pub(crate) extern "C" fn ios_send(descriptor: i32, data: *const libc::c_void, length: usize, flags: i32) -> isize {
    blocking(|| unsafe { libc::send(descriptor, data, length, host_message_flags(flags)) })
}

pub(crate) extern "C" fn ios_sendto(
    descriptor: i32,
    data: *const libc::c_void,
    length: usize,
    flags: i32,
    address: *const u8,
    address_length: u32,
) -> isize {
    let host = if address.is_null() {
        None
    } else {
        match unsafe { host_address(address, address_length) } {
            Some(host) if on_this_device(&host) || global_mode() == OfflineMode::Record => Some(host),
            Some(_) => {
                unreachable_error("sendto");
                return -1;
            }
            None => return -1,
        }
    };
    if host.is_some() {
        bind_loopback_if_unbound(descriptor);
    }
    let (pointer, size) = host
        .as_ref()
        .map_or((std::ptr::null(), 0), |resolved| (resolved.pointer(), resolved.length));
    blocking(|| unsafe { libc::sendto(descriptor, data, length, host_message_flags(flags), pointer, size) })
}

pub(crate) extern "C" fn ios_recv(descriptor: i32, data: *mut libc::c_void, length: usize, flags: i32) -> isize {
    blocking(|| unsafe { libc::recv(descriptor, data, length, host_message_flags(flags)) })
}

pub(crate) extern "C" fn ios_recvfrom(
    descriptor: i32,
    data: *mut libc::c_void,
    length: usize,
    flags: i32,
    address: *mut u8,
    address_length: *mut u32,
) -> isize {
    let mut host = HostAddress::empty();
    let result = blocking(|| unsafe {
        libc::recvfrom(
            descriptor,
            data,
            length,
            host_message_flags(flags),
            host.pointer_mut(),
            &mut host.length,
        )
    });
    if result >= 0 {
        unsafe { write_apple_address(&host, address, address_length) };
    }
    result
}

/// Reports whether `descriptor` is an IPv6 TCP socket that also accepts IPv4 connections.
fn dual_stack_stream(descriptor: i32) -> bool {
    let query = |level: i32, name: i32| {
        let mut value = 0i32;
        let mut size = std::mem::size_of::<i32>() as u32;
        let succeeded =
            unsafe { libc::getsockopt(descriptor, level, name, &mut value as *mut i32 as *mut _, &mut size) } == 0;
        succeeded.then_some(value)
    };
    query(libc::SOL_SOCKET, libc::SO_TYPE) == Some(libc::SOCK_STREAM)
        && query(libc::SOL_SOCKET, libc::SO_DOMAIN) == Some(libc::AF_INET6)
        && query(libc::IPPROTO_IPV6, libc::IPV6_V6ONLY) == Some(0)
}

/// Binds an unbound IP socket to loopback before `listen` or `sendto` would auto-bind wildcard.
///
/// Dual-stack IPv6 TCP sockets are left unbound so they accept both `::1` and `127.0.0.1` while
/// `accept` drops non-local peers.
pub(super) fn bind_loopback_if_unbound(descriptor: i32) {
    if dual_stack_stream(descriptor) {
        return;
    }
    let mut host = HostAddress::empty();
    if unsafe { libc::getsockname(descriptor, host.pointer_mut(), &mut host.length) } != 0 {
        return;
    }
    let port = u16::from_ne_bytes([host.bytes()[2], host.bytes()[3]]);
    let Some(part) = ip_part(&mut host) else { return };
    if port != 0 || !part.iter().all(|&byte| byte == 0) {
        return;
    }
    part.copy_from_slice(loopback_number(part.len()));
    unsafe { libc::bind(descriptor, host.pointer(), host.length) };
}

/// Translates Apple message flags to host flags, always adding `MSG_NOSIGNAL` so broken pipes return `EPIPE`.
pub(super) fn host_message_flags(apple: i32) -> i32 {
    APPLE_MESSAGE_FLAGS
        .iter()
        .filter(|(apple_flag, _)| apple & apple_flag != 0)
        .fold(libc::MSG_NOSIGNAL, |flags, (_, host_flag)| flags | host_flag)
}

/// The Apple flags saying what a received message was (out of band, end of record, cut short).
pub(super) fn apple_message_flags(host: i32) -> i32 {
    let reported = libc::MSG_OOB | libc::MSG_EOR | libc::MSG_TRUNC | libc::MSG_CTRUNC;
    APPLE_MESSAGE_FLAGS
        .iter()
        .filter(|(_, host_flag)| host & reported & host_flag != 0)
        .fold(0, |flags, (apple_flag, _)| flags | apple_flag)
}

fn extract_host_ipv4_port(host: &HostAddress) -> Option<([u8; 4], u16)> {
    let bytes = host.bytes();
    if bytes.len() < 8 {
        return None;
    }
    let family = u16::from_ne_bytes([bytes[0], bytes[1]]) as i32;
    let port = u16::from_be_bytes([bytes[2], bytes[3]]);
    if family == libc::AF_INET {
        return Some(([bytes[4], bytes[5], bytes[6], bytes[7]], port));
    }
    if family == libc::AF_INET6 && bytes.len() >= 24 {
        let address = &bytes[8..24];
        if address[..10] == [0; 10] && address[10] == 0xFF && address[11] == 0xFF {
            return Some(([address[12], address[13], address[14], address[15]], port));
        }
    }
    None
}

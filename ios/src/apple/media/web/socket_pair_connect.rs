//! Offline-aware non-blocking TCP connect, deadline I/O, and strict SSL settings parser.
//!
//! Used by `super::socket_pair_tls` to open non-blocking TCP sockets under Game Bridge's offline
//! setting, send and receive encrypted wire records against a single handshake deadline, and
//! strictly validate Apple's `kCFStreamPropertySocketSecurityLevel` and
//! `kCFStreamPropertySSLSettings` values.
//!
//! Uses `super::cfnetwork`, `crate::apple::core_data::{collections, security, string}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::{io, secure_channel}`, and
//! `gamebridge_offline`.
//!
//! Main parts, in order: `SecurityLevel` and `SslStreamOptions`, offline-aware non-blocking TCP
//! connect, deadline-bounded socket read/write/poll helpers, and strict SSL settings validation.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::os::unix::io::RawFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebridge_offline::{global_mode, socket_http, OfflineMode};

use super::cfnetwork::NETWORK_UNREACHABLE;
use crate::apple::core_data::security::key_management::local_identity_from_cf_array;
use crate::apple::core_data::security::trust::{create_trust_for_der_chain, make_certificate_object};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::io::apple_errno;
use crate::apple_system::secure_channel::LocalIdentity;

const WIRE_CHUNK_BYTES: usize = 16384;
const CONNECT_TIMEOUT_SECONDS: u64 = 15;
pub(super) const HANDSHAKE_TIMEOUT_SECONDS: u64 = 15;
const IO_TIMEOUT_SECONDS: u64 = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SecurityLevel {
    None,
    NegotiatedSsl,
    Tls10,
    UnsupportedLegacy,
}

#[derive(Clone)]
pub(super) struct SslStreamOptions {
    pub(super) security_level: SecurityLevel,
    pub(super) ssl_peer_name: Option<String>,
    pub(super) disable_peer_name_check: bool,
    pub(super) validates_certificate_chain: bool,
    pub(super) allows_any_root: bool,
    pub(super) is_server: bool,
    pub(super) local_identity: Option<LocalIdentity>,
}

impl Default for SslStreamOptions {
    fn default() -> Self {
        Self {
            security_level: SecurityLevel::None,
            ssl_peer_name: None,
            disable_peer_name_check: false,
            validates_certificate_chain: true,
            allows_any_root: false,
            is_server: false,
            local_identity: None,
        }
    }
}

enum ResolvedHost {
    Addresses(Vec<SocketAddr>),
    SyntheticOffline { ipv4: [u8; 4], port: u16 },
}

/// Resolves and connects a non-blocking TCP socket to `host:port`, honoring offline mode.
pub(super) fn connect_host_tcp(host: &str, port: u16) -> Result<RawFd, isize> {
    if host.is_empty() || port == 0 {
        return Err(NETWORK_UNREACHABLE);
    }
    let deadline = Instant::now() + Duration::from_secs(CONNECT_TIMEOUT_SECONDS);
    match resolve_host_with_offline_policy(host, port)? {
        ResolvedHost::SyntheticOffline { ipv4, port } => {
            let Some(descriptor) =
                socket_http::create_offline_socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_NONBLOCK)
            else {
                return Err(NETWORK_UNREACHABLE);
            };
            match socket_http::connect_offline_socket(descriptor, ipv4, port) {
                Some(Ok(_)) => Ok(descriptor),
                Some(Err(host_error)) => {
                    socket_http::close_offline_socket(descriptor);
                    unsafe { libc::close(descriptor) };
                    Err(apple_errno(host_error) as isize)
                }
                None => {
                    socket_http::close_offline_socket(descriptor);
                    unsafe { libc::close(descriptor) };
                    Err(NETWORK_UNREACHABLE)
                }
            }
        }
        ResolvedHost::Addresses(addresses) => {
            let mut last_error = NETWORK_UNREACHABLE;
            for address in addresses {
                match connect_socket_address(address, deadline) {
                    Ok(descriptor) => return Ok(descriptor),
                    Err(code) => last_error = code,
                }
            }
            Err(last_error)
        }
    }
}

/// Writes all `bytes` to `descriptor` before `deadline` expires.
pub(super) fn write_all_until(descriptor: RawFd, bytes: &[u8], deadline: Instant) -> Result<(), isize> {
    let mut offset = 0usize;
    while offset < bytes.len() {
        let remaining = &bytes[offset..];
        let sent = unsafe {
            libc::send(
                descriptor,
                remaining.as_ptr().cast(),
                remaining.len(),
                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
            )
        };
        if sent > 0 {
            offset += sent as usize;
            continue;
        }
        if sent == 0 {
            return Err(apple_errno(libc::ECONNRESET) as isize);
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EINTR {
            continue;
        }
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            poll_until(descriptor, libc::POLLOUT, deadline)?;
            continue;
        }
        return Err(apple_errno(host_error) as isize);
    }
    Ok(())
}

/// Reads one wire chunk from `descriptor` before `deadline` expires.
pub(super) fn read_wire_chunk_until(descriptor: RawFd, deadline: Instant) -> Result<Vec<u8>, isize> {
    let mut chunk = vec![0u8; WIRE_CHUNK_BYTES];
    loop {
        let received = unsafe { libc::recv(descriptor, chunk.as_mut_ptr().cast(), chunk.len(), libc::MSG_DONTWAIT) };
        if received >= 0 {
            chunk.truncate(received as usize);
            return Ok(chunk);
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EINTR {
            continue;
        }
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            poll_until(descriptor, libc::POLLIN, deadline)?;
            continue;
        }
        return Err(apple_errno(host_error) as isize);
    }
}

/// Returns a standard I/O deadline for post-handshake stream reads and writes.
pub(super) fn io_deadline() -> Instant {
    Instant::now() + Duration::from_secs(IO_TIMEOUT_SECONDS)
}

/// Parses an Apple `kCFStreamSocketSecurityLevel*` string; rejects unrecognized values.
pub(super) fn parse_security_level(level: &str) -> Option<SecurityLevel> {
    match level {
        "kCFStreamSocketSecurityLevelNone" => Some(SecurityLevel::None),
        "kCFStreamSocketSecurityLevelNegotiatedSSL" => Some(SecurityLevel::NegotiatedSsl),
        "kCFStreamSocketSecurityLevelTLSv1" => Some(SecurityLevel::Tls10),
        "kCFStreamSocketSecurityLevelSSLv2" | "kCFStreamSocketSecurityLevelSSLv3" => {
            Some(SecurityLevel::UnsupportedLegacy)
        }
        _ => None,
    }
}

/// Returns the canonical Apple `kCFStreamSocketSecurityLevel*` string for `level`.
pub(super) fn security_level_name(level: SecurityLevel) -> &'static str {
    match level {
        SecurityLevel::None => "kCFStreamSocketSecurityLevelNone",
        SecurityLevel::NegotiatedSsl => "kCFStreamSocketSecurityLevelNegotiatedSSL",
        SecurityLevel::Tls10 => "kCFStreamSocketSecurityLevelTLSv1",
        SecurityLevel::UnsupportedLegacy => "kCFStreamSocketSecurityLevelSSLv3",
    }
}

/// Validates every entry in a `kCFStreamPropertySSLSettings` dictionary before mutating `options`.
pub(super) fn apply_ssl_settings(options: &mut SslStreamOptions, dictionary: Id) -> bool {
    let mut next = options.clone();
    if next.security_level == SecurityLevel::None {
        next.security_level = SecurityLevel::NegotiatedSsl;
    }
    for (key_id, value_id) in collections::dictionary_pairs(dictionary) {
        if key_id == 0 || !string::is_string(key_id) || value_id == 0 {
            return false;
        }
        let key = string::get(key_id);
        match key.as_str() {
            "kCFStreamSSLLevel" => {
                if !string::is_string(value_id) {
                    return false;
                }
                let Some(parsed) = parse_security_level(&string::get(value_id)) else {
                    return false;
                };
                next.security_level = parsed;
            }
            "kCFStreamSSLPeerName" => {
                if string::is_string(value_id) {
                    let name = string::get(value_id);
                    if name.is_empty() {
                        return false;
                    }
                    next.ssl_peer_name = Some(name);
                    next.disable_peer_name_check = false;
                } else if runtime::is_kind_of(value_id, runtime::class_named("NSNull")) {
                    next.ssl_peer_name = None;
                    next.disable_peer_name_check = true;
                } else {
                    return false;
                }
            }
            "kCFStreamSSLValidatesCertificateChain" => {
                if !collections::is_number(value_id) {
                    return false;
                }
                next.validates_certificate_chain = collections::number_as_i64(value_id) != 0;
            }
            "kCFStreamSSLAllowsAnyRoot" => {
                if !collections::is_number(value_id) {
                    return false;
                }
                next.allows_any_root = collections::number_as_i64(value_id) != 0;
            }
            "kCFStreamSSLAllowsExpiredCertificates" | "kCFStreamSSLAllowsExpiredRoots" => {
                if !collections::is_number(value_id) || collections::number_as_i64(value_id) != 0 {
                    return false;
                }
            }
            "kCFStreamSSLIsServer" => {
                if !collections::is_number(value_id) {
                    return false;
                }
                next.is_server = collections::number_as_i64(value_id) != 0;
            }
            "kCFStreamSSLCertificates" => {
                if !collections::is_array(value_id) {
                    return false;
                }
                let Some(identity) = local_identity_from_cf_array(value_id) else {
                    return false;
                };
                next.local_identity = Some(identity);
            }
            _ => return false,
        }
    }
    *options = next;
    true
}

/// Returns the peer IP address string of a connected native socket descriptor, if available.
pub(super) fn peer_ip_of_descriptor(descriptor: RawFd) -> Option<String> {
    if descriptor < 0 {
        return None;
    }
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let status = unsafe { libc::getpeername(descriptor, &mut storage as *mut _ as *mut libc::sockaddr, &mut length) };
    if status != 0 {
        return None;
    }
    match i32::from(storage.ss_family) {
        libc::AF_INET => {
            let ipv4 = unsafe { &*(&storage as *const _ as *const libc::sockaddr_in) };
            Some(Ipv4Addr::from(ipv4.sin_addr.s_addr.to_ne_bytes()).to_string())
        }
        libc::AF_INET6 => {
            let ipv6 = unsafe { &*(&storage as *const _ as *const libc::sockaddr_in6) };
            Some(Ipv6Addr::from(ipv6.sin6_addr.s6_addr).to_string())
        }
        _ => None,
    }
}

/// Builds a retained `(SecTrustRef, CFArrayRef<SecCertificateRef>)` pair from peer DER certs.
pub(super) fn build_peer_trust_objects(chain_der: &[Vec<u8>], server_name: Option<&str>, is_server: bool) -> (Id, Id) {
    if chain_der.is_empty() {
        return (0, 0);
    }
    let trust = create_trust_for_der_chain(chain_der, server_name, !is_server).unwrap_or(0);
    let mut cert_ids = Vec::new();
    for der in chain_der {
        if let Some(parsed) = crate::apple::core_data::security::certificate_from_der(der) {
            if let Some(cert_id) = make_certificate_object(Arc::new(parsed)) {
                cert_ids.push(cert_id);
            }
        }
    }
    let certs_array = collections::array_from(&cert_ids);
    for cert_id in cert_ids {
        counted::release(cert_id);
    }
    (trust, certs_array)
}

fn resolve_host_with_offline_policy(host: &str, port: u16) -> Result<ResolvedHost, isize> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_loopback() {
            return Ok(ResolvedHost::Addresses(vec![SocketAddr::new(ip, port)]));
        }
        return match global_mode() {
            OfflineMode::Off => Err(NETWORK_UNREACHABLE),
            OfflineMode::Offline => {
                if let IpAddr::V4(ipv4) = ip {
                    let octets = ipv4.octets();
                    if socket_http::is_synthetic_ipv4(octets) {
                        return Ok(ResolvedHost::SyntheticOffline { ipv4: octets, port });
                    }
                }
                Err(NETWORK_UNREACHABLE)
            }
            OfflineMode::Record | OfflineMode::Online => Ok(ResolvedHost::Addresses(vec![SocketAddr::new(ip, port)])),
        };
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(ResolvedHost::Addresses(vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
        ]));
    }
    match global_mode() {
        OfflineMode::Off => Err(NETWORK_UNREACHABLE),
        OfflineMode::Offline => match socket_http::resolve_synthetic_host(host) {
            Some(ipv4) => Ok(ResolvedHost::SyntheticOffline { ipv4, port }),
            None => Err(NETWORK_UNREACHABLE),
        },
        OfflineMode::Record | OfflineMode::Online => {
            let addresses: Vec<SocketAddr> = (host, port)
                .to_socket_addrs()
                .map(|iterator| iterator.collect())
                .unwrap_or_default();
            if addresses.is_empty() {
                Err(NETWORK_UNREACHABLE)
            } else {
                Ok(ResolvedHost::Addresses(addresses))
            }
        }
    }
}

fn connect_socket_address(address: SocketAddr, deadline: Instant) -> Result<RawFd, isize> {
    if !address.ip().is_loopback() && !global_mode().reaches_internet() {
        return Err(NETWORK_UNREACHABLE);
    }
    let domain = match address {
        SocketAddr::V4(_) => libc::AF_INET,
        SocketAddr::V6(_) => libc::AF_INET6,
    };
    let descriptor = unsafe { libc::socket(domain, libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, 0) };
    if descriptor < 0 {
        return Err(apple_errno(unsafe { *crate::apple_system::host_errno() }) as isize);
    }
    let result = match address {
        SocketAddr::V4(ipv4) => {
            let mut raw: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            raw.sin_family = libc::AF_INET as libc::sa_family_t;
            raw.sin_port = ipv4.port().to_be();
            raw.sin_addr = libc::in_addr {
                s_addr: u32::from_ne_bytes(ipv4.ip().octets()),
            };
            unsafe {
                libc::connect(
                    descriptor,
                    &raw as *const libc::sockaddr_in as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                )
            }
        }
        SocketAddr::V6(ipv6) => {
            let mut raw: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            raw.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            raw.sin6_port = ipv6.port().to_be();
            raw.sin6_addr = libc::in6_addr {
                s6_addr: ipv6.ip().octets(),
            };
            unsafe {
                libc::connect(
                    descriptor,
                    &raw as *const libc::sockaddr_in6 as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                )
            }
        }
    };
    if result == 0 {
        return Ok(descriptor);
    }
    let host_error = unsafe { *crate::apple_system::host_errno() };
    if host_error != libc::EINPROGRESS && host_error != libc::EWOULDBLOCK {
        unsafe { libc::close(descriptor) };
        return Err(apple_errno(host_error) as isize);
    }
    if let Err(code) = poll_until(descriptor, libc::POLLOUT, deadline) {
        unsafe { libc::close(descriptor) };
        return Err(code);
    }
    let mut socket_error: libc::c_int = 0;
    let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let ok = unsafe {
        libc::getsockopt(
            descriptor,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&mut socket_error as *mut libc::c_int).cast(),
            &mut length,
        )
    };
    if ok != 0 || socket_error != 0 {
        let code = apple_errno(if socket_error != 0 { socket_error } else { libc::EIO }) as isize;
        unsafe { libc::close(descriptor) };
        return Err(code);
    }
    Ok(descriptor)
}

fn poll_until(descriptor: RawFd, events: i16, deadline: Instant) -> Result<(), isize> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(apple_errno(libc::ETIMEDOUT) as isize);
        }
        let remaining_millis = deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(i32::MAX as u128)
            .max(1) as i32;
        let mut entry = libc::pollfd {
            fd: descriptor,
            events,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut entry, 1, remaining_millis) };
        if ready > 0 {
            return Ok(());
        }
        if ready == 0 {
            return Err(apple_errno(libc::ETIMEDOUT) as isize);
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error != libc::EINTR {
            return Err(apple_errno(host_error) as isize);
        }
    }
}

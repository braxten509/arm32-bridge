//! Low-level POSIX socket configuration, address conversion, buffer queries, and wake pipes.
//!
//! Used by `super::{connection_io, connections, connection_worker, connection_pumps, listeners,
//! listener_worker}` to convert between Rust `SocketAddr` and Linux/Android `sockaddr_storage`,
//! apply IP/TCP/UDP options, bind sockets under offline rules, and wake `poll` loops.
//!
//! Uses `super::{parameters, protocols}`, `crate::apple_system::io`, and `gamebridge_offline`.
//!
//! Main parts, in order: error constants, `WakePipe`, address conversion and loopback helpers,
//! socket binding/option/close helpers, and TCP buffer queries.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::io::RawFd;

use gamebridge_offline::{global_mode, socket_http, OfflineMode};

use super::parameters::ParametersSnapshot;
use super::protocols::{IpOptionsState, TcpOptionsState, UdpOptionsState};
use crate::apple_system::io::apple_errno;

/// Darwin `ENETUNREACH` (51), reported when an off-device destination is blocked offline.
pub(super) const DARWIN_ENETUNREACH: i32 = 51;
/// Darwin `ECANCELED` (89), reported to pending operations on cancellation.
pub(super) const DARWIN_ECANCELED: i32 = 89;
/// Darwin `ENOTCONN` (57), reported once both ends of a WebSocket said goodbye.
pub(super) const DARWIN_ENOTCONN: i32 = 57;
/// Darwin `EINVAL` (22).
pub(super) const DARWIN_EINVAL: i32 = 22;
/// Darwin `ETIMEDOUT` (60).
pub(super) const DARWIN_ETIMEDOUT: i32 = 60;
/// Darwin `ENOTSUP` (45).
pub(super) const DARWIN_ENOTSUP: i32 = 45;

/// Linux/Android `SO_NO_CHECK` (`asm-generic/socket.h`), omitted from `libc` on Android.
const SOCKET_OPTION_NO_CHECK: i32 = 11;

const WAKE_BYTE: [u8; 1] = [1];
const WAKE_DRAIN_BYTES: usize = 64;

/// Self-pipe used to interrupt `libc::poll` immediately when state or queues change.
pub(super) struct WakePipe {
    read_descriptor: RawFd,
    write_descriptor: RawFd,
}

impl WakePipe {
    pub(super) fn create() -> Option<Self> {
        let mut descriptors = [-1 as RawFd; 2];
        if unsafe { libc::pipe(descriptors.as_mut_ptr()) } != 0 {
            return None;
        }
        set_nonblocking(descriptors[0], true);
        set_nonblocking(descriptors[1], true);
        set_close_on_exec(descriptors[0]);
        set_close_on_exec(descriptors[1]);
        Some(Self {
            read_descriptor: descriptors[0],
            write_descriptor: descriptors[1],
        })
    }

    pub(super) fn read_descriptor(&self) -> RawFd {
        self.read_descriptor
    }

    pub(super) fn wake(&self) {
        let _ = unsafe {
            libc::write(
                self.write_descriptor,
                WAKE_BYTE.as_ptr() as *const libc::c_void,
                WAKE_BYTE.len(),
            )
        };
    }

    pub(super) fn drain(&self) {
        let mut scratch = [0u8; WAKE_DRAIN_BYTES];
        loop {
            let count = unsafe {
                libc::read(
                    self.read_descriptor,
                    scratch.as_mut_ptr() as *mut libc::c_void,
                    scratch.len(),
                )
            };
            if count <= 0 {
                break;
            }
        }
    }
}

impl Drop for WakePipe {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.read_descriptor);
            libc::close(self.write_descriptor);
        }
    }
}

/// Reports whether `ip_address` is strictly on this device (loopback or IPv4-mapped loopback).
pub(super) fn is_loopback_ip(ip_address: IpAddr) -> bool {
    match ip_address {
        IpAddr::V4(ipv4) => ipv4.is_loopback(),
        IpAddr::V6(ipv6) => ipv6.is_loopback() || ipv6.to_ipv4_mapped().is_some_and(|ipv4| ipv4.is_loopback()),
    }
}

/// Binds `descriptor` to `address`, enforcing loopback when off-device binds are not permitted.
pub(super) fn bind_socket_address(descriptor: RawFd, address: SocketAddr, reuse_address: bool) -> Result<(), i32> {
    if reuse_address {
        set_int_option(descriptor, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1);
    }
    let effective = if address.ip().is_unspecified() && global_mode() != OfflineMode::Record {
        match address {
            SocketAddr::V4(ipv4) => SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), ipv4.port()),
            SocketAddr::V6(ipv6) => SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), ipv6.port()),
        }
    } else if !is_loopback_ip(address.ip()) && !address.ip().is_unspecified() && global_mode() != OfflineMode::Record {
        return Err(DARWIN_ENETUNREACH);
    } else {
        address
    };
    let (storage, length) = socket_address_to_host(effective);
    if unsafe { libc::bind(descriptor, &storage as *const _ as *const libc::sockaddr, length) } != 0 {
        return Err(current_darwin_errno());
    }
    Ok(())
}

/// Applies configured IP, TCP, UDP, and address-reuse options onto `descriptor`.
pub(super) fn apply_socket_options(descriptor: RawFd, domain: i32, is_udp: bool, parameters: &ParametersSnapshot) {
    if parameters.reuse_local_address {
        set_int_option(descriptor, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1);
    }
    apply_ip_options(descriptor, domain, &parameters.stack.ip_options);
    if is_udp {
        apply_udp_options(descriptor, domain, &parameters.stack.udp_options);
    } else {
        apply_tcp_options(descriptor, &parameters.stack.tcp_options);
    }
}

/// Reads the local `SocketAddr` currently bound to `descriptor`, if it is an IPv4 or IPv6 socket.
pub(super) fn socket_local_address(descriptor: RawFd) -> Option<SocketAddr> {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    if unsafe { libc::getsockname(descriptor, &mut storage as *mut _ as *mut libc::sockaddr, &mut length) } != 0 {
        return None;
    }
    host_to_socket_address(&storage)
}

/// Reads the remote peer `SocketAddr` of `descriptor`, if connected over IPv4 or IPv6.
pub(super) fn socket_peer_address(descriptor: RawFd) -> Option<SocketAddr> {
    if let Some((ipv4, port)) = socket_http::offline_peer_address(descriptor) {
        return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ipv4)), port));
    }
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    if unsafe { libc::getpeername(descriptor, &mut storage as *mut _ as *mut libc::sockaddr, &mut length) } != 0 {
        return None;
    }
    host_to_socket_address(&storage)
}

/// Queries available receive and send buffer byte counts on a live TCP socket.
pub(super) fn query_tcp_buffers(descriptor: RawFd) -> (u32, u32) {
    let mut readable = 0i32;
    let receive = if unsafe { libc::ioctl(descriptor, libc::FIONREAD as _, &mut readable) } == 0 {
        readable.max(0) as u32
    } else {
        0
    };
    let mut send_size = 0i32;
    let mut option_length = std::mem::size_of::<i32>() as libc::socklen_t;
    let send = if unsafe {
        libc::getsockopt(
            descriptor,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            &mut send_size as *mut i32 as *mut libc::c_void,
            &mut option_length,
        )
    } == 0
    {
        send_size.max(0) as u32
    } else {
        0
    };
    (receive, send)
}

/// Converts a host `sockaddr_storage` into a Rust `SocketAddr`.
pub(super) fn host_to_socket_address(storage: &libc::sockaddr_storage) -> Option<SocketAddr> {
    match storage.ss_family as i32 {
        libc::AF_INET => {
            let ipv4 = unsafe { &*(storage as *const _ as *const libc::sockaddr_in) };
            let octets = ipv4.sin_addr.s_addr.to_ne_bytes();
            let port = u16::from_be(ipv4.sin_port);
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port))
        }
        libc::AF_INET6 => {
            let ipv6 = unsafe { &*(storage as *const _ as *const libc::sockaddr_in6) };
            let port = u16::from_be(ipv6.sin6_port);
            Some(SocketAddr::new(
                IpAddr::V6(Ipv6Addr::from(ipv6.sin6_addr.s6_addr)),
                port,
            ))
        }
        _ => None,
    }
}

/// Converts a Rust `SocketAddr` into a host `sockaddr_storage` and byte length.
pub(super) fn socket_address_to_host(address: SocketAddr) -> (libc::sockaddr_storage, libc::socklen_t) {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    match address {
        SocketAddr::V4(ipv4) => {
            let target = unsafe { &mut *(&mut storage as *mut _ as *mut libc::sockaddr_in) };
            target.sin_family = libc::AF_INET as libc::sa_family_t;
            target.sin_port = ipv4.port().to_be();
            target.sin_addr = libc::in_addr {
                s_addr: u32::from_ne_bytes(ipv4.ip().octets()),
            };
            (storage, std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t)
        }
        SocketAddr::V6(ipv6) => {
            let target = unsafe { &mut *(&mut storage as *mut _ as *mut libc::sockaddr_in6) };
            target.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            target.sin6_port = ipv6.port().to_be();
            target.sin6_flowinfo = ipv6.flowinfo();
            target.sin6_addr = libc::in6_addr {
                s6_addr: ipv6.ip().octets(),
            };
            target.sin6_scope_id = ipv6.scope_id();
            (storage, std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t)
        }
    }
}

/// Sets or clears `O_NONBLOCK` on `descriptor`.
pub(super) fn set_nonblocking(descriptor: RawFd, nonblocking: bool) {
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL, 0) };
    if flags >= 0 {
        let updated = if nonblocking {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };
        unsafe { libc::fcntl(descriptor, libc::F_SETFL, updated) };
    }
}

/// Sets `FD_CLOEXEC` on `descriptor`.
pub(super) fn set_close_on_exec(descriptor: RawFd) {
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD, 0) };
    if flags >= 0 {
        unsafe { libc::fcntl(descriptor, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    }
}

/// Sets a `SO_LINGER` zero timeout for abortive `nw_connection_force_cancel` resets.
pub(super) fn set_abortive_linger(descriptor: RawFd) {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    unsafe {
        libc::setsockopt(
            descriptor,
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            &linger as *const libc::linger as *const libc::c_void,
            std::mem::size_of::<libc::linger>() as libc::socklen_t,
        );
    }
}

/// Closes a socket descriptor, also cleaning up synthetic offline socket state when applicable.
pub(super) fn close_socket(descriptor: RawFd) {
    if descriptor < 0 {
        return;
    }
    if socket_http::is_offline_socket(descriptor) {
        socket_http::close_offline_socket(descriptor);
    }
    unsafe { libc::close(descriptor) };
}

/// Translates the current thread's host `errno` into Darwin's numbering.
pub(super) fn current_darwin_errno() -> i32 {
    apple_errno(unsafe { *crate::apple_system::host_errno() })
}

fn apply_ip_options(descriptor: RawFd, domain: i32, ip_options: &IpOptionsState) {
    if ip_options.hop_limit > 0 {
        let hops = i32::from(ip_options.hop_limit);
        if domain == libc::AF_INET {
            set_int_option(descriptor, libc::IPPROTO_IP, libc::IP_TTL, hops);
        } else if domain == libc::AF_INET6 {
            set_int_option(descriptor, libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS, hops);
        }
    }
    if ip_options.disable_fragmentation && domain == libc::AF_INET {
        set_int_option(
            descriptor,
            libc::IPPROTO_IP,
            libc::IP_MTU_DISCOVER,
            libc::IP_PMTUDISC_DO,
        );
    }
}

fn apply_tcp_options(descriptor: RawFd, tcp_options: &TcpOptionsState) {
    if tcp_options.no_delay {
        set_int_option(descriptor, libc::IPPROTO_TCP, libc::TCP_NODELAY, 1);
    }
    if tcp_options.no_push {
        set_int_option(descriptor, libc::IPPROTO_TCP, libc::TCP_CORK, 1);
    }
    if tcp_options.enable_keepalive {
        set_int_option(descriptor, libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1);
    }
    if tcp_options.keepalive_count > 0 {
        set_int_option(
            descriptor,
            libc::IPPROTO_TCP,
            libc::TCP_KEEPCNT,
            tcp_options.keepalive_count as i32,
        );
    }
    if tcp_options.keepalive_idle_time > 0 {
        set_int_option(
            descriptor,
            libc::IPPROTO_TCP,
            libc::TCP_KEEPIDLE,
            tcp_options.keepalive_idle_time as i32,
        );
    }
    if tcp_options.keepalive_interval > 0 {
        set_int_option(
            descriptor,
            libc::IPPROTO_TCP,
            libc::TCP_KEEPINTVL,
            tcp_options.keepalive_interval as i32,
        );
    }
    if tcp_options.maximum_segment_size > 0 {
        set_int_option(
            descriptor,
            libc::IPPROTO_TCP,
            libc::TCP_MAXSEG,
            tcp_options.maximum_segment_size as i32,
        );
    }
}

fn apply_udp_options(descriptor: RawFd, domain: i32, udp_options: &UdpOptionsState) {
    if udp_options.prefer_no_checksum && domain == libc::AF_INET {
        set_int_option(descriptor, libc::SOL_SOCKET, SOCKET_OPTION_NO_CHECK, 1);
    }
}

fn set_int_option(descriptor: RawFd, level: i32, name: i32, value: i32) {
    unsafe {
        libc::setsockopt(
            descriptor,
            level,
            name,
            &value as *const i32 as *const libc::c_void,
            std::mem::size_of::<i32>() as libc::socklen_t,
        );
    }
}

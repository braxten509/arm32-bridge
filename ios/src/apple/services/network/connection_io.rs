//! Endpoint resolution, in-process Bonjour lookup, and non-blocking socket connection helpers.
//!
//! Used by `super::connection_worker` and `super::listeners` to resolve endpoints under Game
//! Bridge's offline policy, register/resolve local Bonjour services, and open non-blocking IP,
//! Unix, or synthetic offline sockets.
//!
//! Uses `super::{endpoints, interfaces, parameters, protocols, socket_helpers, support}`,
//! `crate::apple_system::io`, and `gamebridge_offline`.
//!
//! Main parts, in order: timeout/DNS constants, local Bonjour table and `ConnectTarget`,
//! `resolve_target`, and IP/Unix/synthetic connect functions.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::os::unix::io::RawFd;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gamebridge_offline::{global_mode, socket_http, OfflineMode};

use super::endpoints::{
    apple_bytes_to_socket_address, apple_bytes_to_unix_path, socket_address_to_apple_bytes, EndpointKind,
};
use super::interfaces::{INTERFACE_TYPE_LOOPBACK, INTERFACE_TYPE_OTHER, INTERFACE_TYPE_WIFI};
use super::parameters::ParametersSnapshot;
use super::protocols::{ProtocolKind, IP_VERSION_4, IP_VERSION_6};
use super::socket_helpers::{
    apply_socket_options, bind_socket_address, current_darwin_errno, is_loopback_ip, set_close_on_exec,
    set_nonblocking, socket_address_to_host, WakePipe, DARWIN_ECANCELED, DARWIN_EINVAL, DARWIN_ENETUNREACH,
    DARWIN_ETIMEDOUT,
};
use super::support::{ERROR_DOMAIN_DNS, ERROR_DOMAIN_POSIX};
use crate::apple_system::io::apple_errno;

/// `kDNSServiceErr_NoSuchName` (-65538).
const DNS_ERROR_NO_SUCH_NAME: i32 = -65538;
const DEFAULT_CONNECT_TIMEOUT_SECONDS: u64 = 30;
const POLL_SLICE_MILLISECONDS: i32 = 250;
const SOCKADDR_UN_MAX_PATH: usize = 107;

#[derive(Clone)]
struct LocalBonjourEntry {
    address: SocketAddr,
    text_record: Vec<u8>,
}

/// Outcome of resolving an endpoint under the active parameters and offline policy.
pub(super) enum ConnectTarget {
    SocketAddresses {
        addresses: Vec<SocketAddr>,
        is_loopback: bool,
    },
    UnixPath(String),
    SyntheticOffline {
        ipv4: [u8; 4],
        port: u16,
    },
    Waiting(i32),
    Failed {
        domain: i32,
        code: i32,
    },
}

fn bonjour_directory() -> &'static Mutex<HashMap<(String, String, String), LocalBonjourEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<(String, String, String), LocalBonjourEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers an in-process Bonjour service advertised by a local `nw_listener_t`.
pub(super) fn register_local_bonjour(
    domain: &str,
    service_type: &str,
    name: &str,
    address: SocketAddr,
    text_record: &[u8],
) {
    bonjour_directory()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            (domain.to_string(), service_type.to_string(), name.to_string()),
            LocalBonjourEntry {
                address,
                text_record: text_record.to_vec(),
            },
        );
    super::browser::notify_service_added(domain, service_type, name, text_record);
}

/// Removes an in-process Bonjour service when its listener stops or cancels.
pub(super) fn unregister_local_bonjour(domain: &str, service_type: &str, name: &str) {
    let removed = bonjour_directory()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(domain.to_string(), service_type.to_string(), name.to_string()))
        .is_some();
    if removed {
        super::browser::notify_service_removed(domain, service_type, name);
    }
}

/// Lists all currently advertised local Bonjour services as `(domain, type, name, txt_bytes)`.
pub(super) fn list_local_bonjour() -> Vec<(String, String, String, Vec<u8>)> {
    bonjour_directory()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .map(|((domain, service_type, name), entry)| {
            (
                domain.clone(),
                service_type.clone(),
                name.clone(),
                entry.text_record.clone(),
            )
        })
        .collect()
}

/// Checks interface requirements/prohibitions and resolves `endpoint` under offline rules.
pub(super) fn resolve_target(endpoint: &EndpointKind, parameters: &ParametersSnapshot) -> ConnectTarget {
    let is_udp = parameters.stack.transport_kind == Some(ProtocolKind::Udp);
    match endpoint {
        EndpointKind::Address { apple_sockaddr, .. } => resolve_address_endpoint(apple_sockaddr, is_udp, parameters),
        EndpointKind::Host { hostname, port } => {
            resolve_host_endpoint(&hostname.to_string_lossy(), *port, is_udp, parameters)
        }
        EndpointKind::BonjourService {
            name,
            service_type,
            domain,
        } => resolve_bonjour_endpoint(
            &domain.to_string_lossy(),
            &service_type.to_string_lossy(),
            &name.to_string_lossy(),
        ),
    }
}

/// Connects a non-blocking TCP or UDP socket to `target_address`, aborting early if `is_cancelled` triggers.
pub(super) fn connect_ip_socket(
    target_address: SocketAddr,
    is_udp: bool,
    parameters: &ParametersSnapshot,
    wake_pipe: &WakePipe,
    is_cancelled: &impl Fn() -> bool,
) -> Result<RawFd, i32> {
    let domain = match target_address {
        SocketAddr::V4(_) => libc::AF_INET,
        SocketAddr::V6(_) => libc::AF_INET6,
    };
    let socket_type = if is_udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM };
    let descriptor = unsafe { libc::socket(domain, socket_type, 0) };
    if descriptor < 0 {
        return Err(current_darwin_errno());
    }
    set_close_on_exec(descriptor);
    set_nonblocking(descriptor, true);
    apply_socket_options(descriptor, domain, is_udp, parameters);

    let local_bind = match &parameters.local_endpoint {
        Some(EndpointKind::Address { apple_sockaddr, .. }) => apple_bytes_to_socket_address(apple_sockaddr),
        Some(EndpointKind::Host { hostname, port }) if hostname.as_bytes().is_empty() && *port != 0 => {
            Some(match target_address {
                SocketAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), *port),
                SocketAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), *port),
            })
        }
        _ => None,
    };
    if let Some(local_address) = local_bind {
        if let Err(code) = bind_socket_address(descriptor, local_address, parameters.reuse_local_address) {
            unsafe { libc::close(descriptor) };
            return Err(code);
        }
    }

    if !is_loopback_ip(target_address.ip()) && !global_mode().reaches_internet() {
        unsafe { libc::close(descriptor) };
        return Err(DARWIN_ENETUNREACH);
    }

    let (storage, length) = socket_address_to_host(target_address);
    let result = unsafe { libc::connect(descriptor, &storage as *const _ as *const libc::sockaddr, length) };
    if result == 0 {
        return Ok(descriptor);
    }
    let host_error = unsafe { *crate::apple_system::host_errno() };
    if host_error != libc::EINPROGRESS && host_error != libc::EWOULDBLOCK {
        unsafe { libc::close(descriptor) };
        return Err(apple_errno(host_error));
    }
    wait_nonblocking_connect(
        descriptor,
        parameters.stack.tcp_options.connection_timeout,
        wake_pipe,
        is_cancelled,
    )
}

/// Connects a non-blocking Unix domain stream or datagram socket to `path`.
pub(super) fn connect_unix_socket(path: &str, is_udp: bool) -> Result<RawFd, i32> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes.len() > SOCKADDR_UN_MAX_PATH {
        return Err(DARWIN_EINVAL);
    }
    let socket_type = if is_udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM };
    let descriptor = unsafe { libc::socket(libc::AF_UNIX, socket_type, 0) };
    if descriptor < 0 {
        return Err(current_darwin_errno());
    }
    set_close_on_exec(descriptor);
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), address.sun_path.as_mut_ptr() as *mut u8, bytes.len());
    }
    let length = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    if unsafe { libc::connect(descriptor, &address as *const _ as *const libc::sockaddr, length) } != 0 {
        let code = current_darwin_errno();
        unsafe { libc::close(descriptor) };
        return Err(code);
    }
    set_nonblocking(descriptor, true);
    Ok(descriptor)
}

/// Connects a synthetic in-process offline TCP socketpair for `OfflineMode::Offline`.
pub(super) fn connect_synthetic_offline(ipv4: [u8; 4], port: u16) -> Result<RawFd, i32> {
    let Some(descriptor) = socket_http::create_offline_socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_NONBLOCK)
    else {
        return Err(DARWIN_ENETUNREACH);
    };
    match socket_http::connect_offline_socket(descriptor, ipv4, port) {
        Some(Ok(_)) => Ok(descriptor),
        Some(Err(host_error)) => {
            socket_http::close_offline_socket(descriptor);
            unsafe { libc::close(descriptor) };
            Err(apple_errno(host_error))
        }
        None => {
            socket_http::close_offline_socket(descriptor);
            unsafe { libc::close(descriptor) };
            Err(DARWIN_ENETUNREACH)
        }
    }
}

fn resolve_address_endpoint(apple_sockaddr: &[u8], is_udp: bool, parameters: &ParametersSnapshot) -> ConnectTarget {
    if let Some(path) = apple_bytes_to_unix_path(apple_sockaddr) {
        return ConnectTarget::UnixPath(path);
    }
    let Some(socket_address) = apple_bytes_to_socket_address(apple_sockaddr) else {
        return ConnectTarget::Failed {
            domain: ERROR_DOMAIN_POSIX,
            code: DARWIN_EINVAL,
        };
    };
    if !matches_ip_version(socket_address.ip(), parameters.stack.ip_options.version) {
        return ConnectTarget::Failed {
            domain: ERROR_DOMAIN_POSIX,
            code: DARWIN_ENETUNREACH,
        };
    }
    if is_loopback_ip(socket_address.ip()) {
        if !interface_allowed(INTERFACE_TYPE_LOOPBACK, parameters) {
            return ConnectTarget::Waiting(DARWIN_ENETUNREACH);
        }
        return ConnectTarget::SocketAddresses {
            addresses: vec![socket_address],
            is_loopback: true,
        };
    }
    if parameters.local_only || !interface_allowed(INTERFACE_TYPE_WIFI, parameters) {
        return ConnectTarget::Waiting(DARWIN_ENETUNREACH);
    }
    match global_mode() {
        OfflineMode::Off => ConnectTarget::Waiting(DARWIN_ENETUNREACH),
        OfflineMode::Offline => {
            if !is_udp {
                if let SocketAddr::V4(ipv4) = socket_address {
                    let octets = ipv4.ip().octets();
                    if socket_http::is_synthetic_ipv4(octets) {
                        return ConnectTarget::SyntheticOffline {
                            ipv4: octets,
                            port: ipv4.port(),
                        };
                    }
                }
            }
            ConnectTarget::Waiting(DARWIN_ENETUNREACH)
        }
        OfflineMode::Record | OfflineMode::Online => ConnectTarget::SocketAddresses {
            addresses: vec![socket_address],
            is_loopback: false,
        },
    }
}

fn resolve_host_endpoint(host_text: &str, port: u16, is_udp: bool, parameters: &ParametersSnapshot) -> ConnectTarget {
    if let Ok(ip_address) = host_text.parse::<IpAddr>() {
        let address = SocketAddr::new(ip_address, port);
        let bytes = socket_address_to_apple_bytes(address);
        return resolve_address_endpoint(&bytes, is_udp, parameters);
    }
    if host_text.eq_ignore_ascii_case("localhost") {
        if !interface_allowed(INTERFACE_TYPE_LOOPBACK, parameters) {
            return ConnectTarget::Waiting(DARWIN_ENETUNREACH);
        }
        let mut candidates = Vec::new();
        if parameters.stack.ip_options.version != IP_VERSION_6 {
            candidates.push(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
        }
        if parameters.stack.ip_options.version != IP_VERSION_4 {
            candidates.push(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port));
        }
        return ConnectTarget::SocketAddresses {
            addresses: candidates,
            is_loopback: true,
        };
    }
    if parameters.local_only || !interface_allowed(INTERFACE_TYPE_WIFI, parameters) {
        return ConnectTarget::Waiting(DARWIN_ENETUNREACH);
    }
    match global_mode() {
        OfflineMode::Off => ConnectTarget::Waiting(DARWIN_ENETUNREACH),
        OfflineMode::Offline => {
            if is_udp {
                return ConnectTarget::Waiting(DARWIN_ENETUNREACH);
            }
            match socket_http::resolve_synthetic_host(host_text) {
                Some(ipv4) => ConnectTarget::SyntheticOffline { ipv4, port },
                None => ConnectTarget::Failed {
                    domain: ERROR_DOMAIN_DNS,
                    code: DNS_ERROR_NO_SUCH_NAME,
                },
            }
        }
        OfflineMode::Record | OfflineMode::Online => {
            let resolved: Vec<SocketAddr> = match (host_text, port).to_socket_addrs() {
                Ok(iterator) => iterator
                    .filter(|address| matches_ip_version(address.ip(), parameters.stack.ip_options.version))
                    .collect(),
                Err(_) => Vec::new(),
            };
            if resolved.is_empty() {
                return ConnectTarget::Failed {
                    domain: ERROR_DOMAIN_DNS,
                    code: DNS_ERROR_NO_SUCH_NAME,
                };
            }
            let all_loopback = resolved.iter().all(|address| is_loopback_ip(address.ip()));
            ConnectTarget::SocketAddresses {
                addresses: resolved,
                is_loopback: all_loopback,
            }
        }
    }
}

fn resolve_bonjour_endpoint(domain: &str, service_type: &str, name: &str) -> ConnectTarget {
    let key = (domain.to_string(), service_type.to_string(), name.to_string());
    let found = bonjour_directory()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned();
    match found {
        Some(entry) => ConnectTarget::SocketAddresses {
            addresses: vec![entry.address],
            is_loopback: true,
        },
        None => ConnectTarget::Failed {
            domain: ERROR_DOMAIN_DNS,
            code: DNS_ERROR_NO_SUCH_NAME,
        },
    }
}

fn wait_nonblocking_connect(
    descriptor: RawFd,
    connection_timeout: u32,
    wake_pipe: &WakePipe,
    is_cancelled: &impl Fn() -> bool,
) -> Result<RawFd, i32> {
    let timeout_seconds = if connection_timeout > 0 {
        u64::from(connection_timeout)
    } else {
        DEFAULT_CONNECT_TIMEOUT_SECONDS
    };
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    loop {
        if is_cancelled() {
            unsafe { libc::close(descriptor) };
            return Err(DARWIN_ECANCELED);
        }
        let now = Instant::now();
        if now >= deadline {
            unsafe { libc::close(descriptor) };
            return Err(DARWIN_ETIMEDOUT);
        }
        let remaining_milliseconds = deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(POLL_SLICE_MILLISECONDS as u128) as i32;
        let mut entries = [
            libc::pollfd {
                fd: descriptor,
                events: libc::POLLOUT,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_pipe.read_descriptor(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe {
            libc::poll(
                entries.as_mut_ptr(),
                entries.len() as libc::nfds_t,
                remaining_milliseconds,
            )
        };
        if ready < 0 {
            let error = unsafe { *crate::apple_system::host_errno() };
            if error == libc::EINTR {
                continue;
            }
            unsafe { libc::close(descriptor) };
            return Err(apple_errno(error));
        }
        if entries[1].revents != 0 {
            wake_pipe.drain();
            if is_cancelled() {
                unsafe { libc::close(descriptor) };
                return Err(DARWIN_ECANCELED);
            }
        }
        if entries[0].revents != 0 {
            let mut socket_error = 0i32;
            let mut size = std::mem::size_of::<i32>() as libc::socklen_t;
            let queried = unsafe {
                libc::getsockopt(
                    descriptor,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    &mut socket_error as *mut i32 as *mut libc::c_void,
                    &mut size,
                )
            };
            if queried != 0 {
                let code = current_darwin_errno();
                unsafe { libc::close(descriptor) };
                return Err(code);
            }
            if socket_error != 0 {
                unsafe { libc::close(descriptor) };
                return Err(apple_errno(socket_error));
            }
            return Ok(descriptor);
        }
    }
}

fn interface_allowed(interface_type: i32, parameters: &ParametersSnapshot) -> bool {
    if parameters.required_interface_type != INTERFACE_TYPE_OTHER
        && parameters.required_interface_type != interface_type
    {
        return false;
    }
    if let Some(required) = &parameters.required_interface {
        if required.interface_type != interface_type {
            return false;
        }
    }
    if parameters.prohibited_interface_types.contains(&interface_type) {
        return false;
    }
    if parameters
        .prohibited_interfaces
        .iter()
        .any(|interface| interface.interface_type == interface_type)
    {
        return false;
    }
    true
}

fn matches_ip_version(ip_address: IpAddr, required_version: u32) -> bool {
    match required_version {
        IP_VERSION_4 => ip_address.is_ipv4(),
        IP_VERSION_6 => ip_address.is_ipv6(),
        _ => true,
    }
}

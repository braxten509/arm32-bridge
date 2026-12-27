//! Network framework endpoints (`nw_endpoint_t`) and Apple socket-address conversions.
//!
//! Used by `super::register` and sibling modules (`parameters`, `path_monitor`, `connection_io`,
//! `connections`, `listeners`) to represent IP, host, Unix, and Bonjour endpoints and translate
//! between Apple `sockaddr` bytes and Rust `SocketAddr` values.
//!
//! Uses `super::support`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: endpoint-type and sockaddr constants, `EndpointKind`, `register`,
//! internal endpoint/sockaddr helpers, and all `nw_endpoint_*` C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::{Mutex, OnceLock};

use super::support::{allocate_cstring, define_network_class, read_cstring};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

/// `nw_endpoint_type_t` values matching `<Network/endpoint.h>`.
const ENDPOINT_TYPE_INVALID: i32 = 0;
const ENDPOINT_TYPE_ADDRESS: i32 = 1;
const ENDPOINT_TYPE_HOST: i32 = 2;
const ENDPOINT_TYPE_BONJOUR_SERVICE: i32 = 3;
const ENDPOINT_TYPE_URL: i32 = 4;

/// Apple `sa_family` and `sockaddr` byte-length constants.
const APPLE_AF_UNIX: u8 = 1;
const APPLE_AF_INET: u8 = 2;
const APPLE_AF_INET6: u8 = 30;
const SOCKADDR_IN_LENGTH: usize = 16;
const SOCKADDR_IN6_LENGTH: usize = 28;
const SOCKADDR_UN_HEADER_LENGTH: usize = 2;
const SOCKADDR_UN_MAX_PATH_BYTES: usize = 103;
const SOCKADDR_UN_MAX_LENGTH: usize = 106;
const APPLE_LOOPBACK: &str = "lo0";

#[derive(Clone)]
pub(super) enum EndpointKind {
    Address {
        apple_sockaddr: Vec<u8>,
        port: u16,
    },
    Host {
        hostname: CString,
        port: u16,
    },
    BonjourService {
        name: CString,
        service_type: CString,
        domain: CString,
    },
}

struct EndpointState {
    kind: EndpointKind,
    interface: Id,
    /// The address in words, which Apple also gives as the host name.
    address_text: Option<CString>,
    web_address: Option<WebAddress>,
}

/// What an endpoint made from a web address remembers of it.
struct WebAddress {
    text: CString,
    scheme: String,
    path: String,
}

static ENDPOINT_CLASS: OnceLock<Class> = OnceLock::new();

fn endpoints() -> &'static Mutex<HashMap<Id, EndpointState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, EndpointState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all `nw_endpoint_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    ENDPOINT_CLASS.set(define_network_class("OS_nw_endpoint")).ok();

    registry.function("nw_endpoint_create_host", endpoint_create_host as usize);
    registry.function("nw_endpoint_create_address", endpoint_create_address as usize);
    registry.function("nw_endpoint_create_unix", endpoint_create_unix as usize);
    registry.function(
        "nw_endpoint_create_bonjour_service",
        endpoint_create_bonjour_service as usize,
    );
    registry.function("nw_endpoint_get_type", endpoint_get_type as usize);
    registry.function("nw_endpoint_get_hostname", endpoint_get_hostname as usize);
    registry.function("nw_endpoint_get_port", endpoint_get_port as usize);
    registry.function("nw_endpoint_get_address", endpoint_get_address as usize);
    registry.function("nw_endpoint_copy_address_string", endpoint_copy_address_string as usize);
    registry.function(
        "nw_endpoint_get_bonjour_service_name",
        endpoint_get_bonjour_service_name as usize,
    );
    registry.function(
        "nw_endpoint_get_bonjour_service_type",
        endpoint_get_bonjour_service_type as usize,
    );
    registry.function(
        "nw_endpoint_get_bonjour_service_domain",
        endpoint_get_bonjour_service_domain as usize,
    );
    registry.function("nw_endpoint_get_url", endpoint_get_url as usize);
    registry.function("nw_endpoint_copy_port_string", endpoint_copy_port_string as usize);
    registry.function("nw_endpoint_set_interface", endpoint_set_interface as usize);
    registry.function("nw_endpoint_copy_interface", endpoint_copy_interface as usize);
}

/// Allocates a `+1` retained address `nw_endpoint_t` from a Rust `SocketAddr`.
pub(super) fn create_endpoint_from_socket_address(address: SocketAddr) -> Id {
    let apple_sockaddr = socket_address_to_apple_bytes(address);
    allocate_endpoint(EndpointKind::Address {
        apple_sockaddr,
        port: address.port(),
    })
}

/// Allocates a `+1` retained Bonjour `nw_endpoint_t` from Rust strings.
pub(super) fn create_bonjour_endpoint_rust(name: &str, service_type: &str, domain: &str) -> Id {
    let Ok(name_text) = CString::new(name) else {
        return 0;
    };
    let Ok(type_text) = CString::new(service_type) else {
        return 0;
    };
    let Ok(domain_text) = CString::new(domain) else {
        return 0;
    };
    allocate_endpoint(EndpointKind::BonjourService {
        name: name_text,
        service_type: type_text,
        domain: domain_text,
    })
}

/// Allocates a `+1` retained endpoint for a web address; one without a scheme or a host gives 0, as with Apple.
pub(super) fn create_url_endpoint_rust(url: &str) -> Id {
    let trimmed = url.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return 0;
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let authority_end = without_fragment.find(['/', '?']).unwrap_or(without_fragment.len());
    let authority = &without_fragment[..authority_end];
    let path_tail = &without_fragment[authority_end..];
    let url_path = if path_tail.is_empty() {
        "/".to_string()
    } else if path_tail.starts_with('?') {
        format!("/{path_tail}")
    } else {
        path_tail.to_string()
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(bracket_end) = authority.strip_prefix('[').and_then(|value| value.find(']')) {
        let host_part = &authority[1..1 + bracket_end];
        let after = &authority[2 + bracket_end..];
        let parsed = after
            .strip_prefix(':')
            .map_or(parse_port_string(scheme), parse_port_string);
        (host_part, parsed)
    } else if let Some((host_part, port_part)) = authority.rsplit_once(':') {
        (host_part, parse_port_string(port_part))
    } else {
        (authority, parse_port_string(scheme))
    };
    let (Ok(hostname), Ok(text)) = (CString::new(host), CString::new(trimmed)) else {
        return 0;
    };
    if host.is_empty() {
        return 0;
    }
    allocate_endpoint_with_url(
        EndpointKind::Host { hostname, port },
        Some(WebAddress {
            text,
            scheme: scheme_lower,
            path: url_path,
        }),
    )
}

/// Returns the parsed URL scheme and request path/query if `endpoint` came from a URL.
pub(super) fn endpoint_url_details(endpoint: Id) -> (Option<String>, Option<String>) {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .and_then(|state| state.web_address.as_ref())
        .map_or((None, None), |known| {
            (Some(known.scheme.clone()), Some(known.path.clone()))
        })
}

/// Returns a cloned snapshot of an endpoint's kind if `endpoint` is valid.
pub(super) fn endpoint_kind(endpoint: Id) -> Option<EndpointKind> {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map(|state| state.kind.clone())
}

/// Parses an Apple `sockaddr` byte slice into a Rust `SocketAddr` (IPv4 or IPv6).
pub(super) fn apple_bytes_to_socket_address(bytes: &[u8]) -> Option<SocketAddr> {
    if bytes.len() < 2 {
        return None;
    }
    match bytes[1] {
        APPLE_AF_INET if bytes.len() >= SOCKADDR_IN_LENGTH => {
            let port = u16::from_be_bytes([bytes[2], bytes[3]]);
            let address = Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]);
            Some(SocketAddr::V4(SocketAddrV4::new(address, port)))
        }
        APPLE_AF_INET6 if bytes.len() >= SOCKADDR_IN6_LENGTH => {
            let port = u16::from_be_bytes([bytes[2], bytes[3]]);
            let flowinfo = u32::from_ne_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&bytes[8..24]);
            let scope_id = u32::from_ne_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(octets),
                port,
                flowinfo,
                scope_id,
            )))
        }
        _ => None,
    }
}

/// Extracts a Unix socket path from an Apple `sockaddr_un` byte slice.
pub(super) fn apple_bytes_to_unix_path(bytes: &[u8]) -> Option<String> {
    if bytes.len() <= SOCKADDR_UN_HEADER_LENGTH || bytes[1] != APPLE_AF_UNIX {
        return None;
    }
    let raw = &bytes[SOCKADDR_UN_HEADER_LENGTH..];
    let length = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    if length == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&raw[..length]).into_owned())
}

/// Converts a Rust `SocketAddr` into Apple's `sockaddr_in` or `sockaddr_in6` byte layout.
pub(super) fn socket_address_to_apple_bytes(address: SocketAddr) -> Vec<u8> {
    match address {
        SocketAddr::V4(ipv4) => {
            let mut bytes = vec![0u8; SOCKADDR_IN_LENGTH];
            bytes[0] = SOCKADDR_IN_LENGTH as u8;
            bytes[1] = APPLE_AF_INET;
            bytes[2..4].copy_from_slice(&ipv4.port().to_be_bytes());
            bytes[4..8].copy_from_slice(&ipv4.ip().octets());
            bytes
        }
        SocketAddr::V6(ipv6) => {
            let mut bytes = vec![0u8; SOCKADDR_IN6_LENGTH];
            bytes[0] = SOCKADDR_IN6_LENGTH as u8;
            bytes[1] = APPLE_AF_INET6;
            bytes[2..4].copy_from_slice(&ipv6.port().to_be_bytes());
            bytes[4..8].copy_from_slice(&ipv6.flowinfo().to_ne_bytes());
            bytes[8..24].copy_from_slice(&ipv6.ip().octets());
            bytes[24..28].copy_from_slice(&ipv6.scope_id().to_ne_bytes());
            bytes
        }
    }
}

/// Parses a port number or well-known service name into a host-byte-order `u16`.
pub(super) fn parse_port_string(port_text: &str) -> u16 {
    let trimmed = port_text.trim();
    if let Ok(number) = trimmed.parse::<u16>() {
        return number;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        "domain" | "dns" => 53,
        "ftp" => 21,
        "ssh" => 22,
        "telnet" => 23,
        "smtp" => 25,
        "ntp" => 123,
        "imap" => 143,
        "ldap" => 389,
        "imaps" => 993,
        _ => 0,
    }
}

fn allocate_endpoint(kind: EndpointKind) -> Id {
    allocate_endpoint_with_url(kind, None)
}

fn allocate_endpoint_with_url(kind: EndpointKind, web_address: Option<WebAddress>) -> Id {
    let Some(&class) = ENDPOINT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let address_text = match &kind {
        EndpointKind::Address { apple_sockaddr, .. } => {
            format_apple_sockaddr(apple_sockaddr).and_then(|text| CString::new(text).ok())
        }
        _ => None,
    };
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            EndpointState {
                kind,
                interface: 0,
                address_text,
                web_address,
            },
        );
    counted::track(object_id, clean_up_endpoint);
    object_id
}

fn clean_up_endpoint(object_id: Id) {
    let interface = endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id)
        .map_or(0, |state| state.interface);
    if interface != 0 {
        counted::release(interface);
    }
    runtime::object_finished(object_id);
}

/// The address a host name spells out, like `127.0.0.1` or `fe80::1%en0`; none for a real name.
fn written_address(hostname: &str, port: u16) -> Option<SocketAddr> {
    if let Ok(address) = hostname.parse::<Ipv4Addr>() {
        return Some(SocketAddr::V4(SocketAddrV4::new(address, port)));
    }
    let (address, scope) = hostname.split_once('%').unwrap_or((hostname, ""));
    let address = address.parse::<Ipv6Addr>().ok()?;
    let scope_id = interface_number(scope);
    Some(SocketAddr::V6(SocketAddrV6::new(address, port, 0, scope_id)))
}

/// The number of the network interface called `name`, which Linux calls `lo` where Apple says `lo0`.
fn interface_number(name: &str) -> u32 {
    let name = if name == APPLE_LOOPBACK { "lo" } else { name };
    let known = CString::new(name).ok().filter(|_| !name.is_empty());
    known.map_or(0, |name| unsafe { libc::if_nametoindex(name.as_ptr()) })
}

/// The other way round: Apple's name of an interface.
fn interface_name(number: u32) -> Option<String> {
    let mut buffer = [0 as libc::c_char; libc::IF_NAMESIZE];
    if unsafe { libc::if_indextoname(number, buffer.as_mut_ptr()) }.is_null() {
        return None;
    }
    let name = read_cstring(buffer.as_ptr())?;
    Some(if name == "lo" { APPLE_LOOPBACK.into() } else { name })
}

extern "C" fn endpoint_create_host(hostname: *const libc::c_char, port: *const libc::c_char) -> Id {
    let (Some(hostname_text), Some(port_text)) = (read_cstring(hostname), read_cstring(port)) else {
        return 0;
    };
    let Ok(hostname_value) = CString::new(hostname_text) else {
        return 0;
    };
    let port_number = parse_port_string(&port_text);
    let is_port = port_number != 0 || port_text.trim().parse::<u16>().is_ok();
    if !is_port {
        return 0;
    }
    if let Some(address) = written_address(&hostname_value.to_string_lossy(), port_number) {
        return create_endpoint_from_socket_address(address);
    }
    allocate_endpoint(EndpointKind::Host {
        hostname: hostname_value,
        port: port_number,
    })
}

extern "C" fn endpoint_create_address(address: *const u8) -> Id {
    if address.is_null() {
        return 0;
    }
    let raw_length = unsafe { *address } as usize;
    let family = unsafe { *address.add(1) };
    let copy_length = match family {
        APPLE_AF_INET => SOCKADDR_IN_LENGTH,
        APPLE_AF_INET6 => SOCKADDR_IN6_LENGTH,
        APPLE_AF_UNIX => {
            if raw_length <= SOCKADDR_UN_HEADER_LENGTH || raw_length > SOCKADDR_UN_MAX_LENGTH {
                return 0;
            }
            raw_length
        }
        _ => return 0,
    };
    if raw_length != 0 && raw_length < copy_length {
        return 0;
    }
    let mut bytes = unsafe { std::slice::from_raw_parts(address, copy_length) }.to_vec();
    bytes[0] = copy_length as u8;
    let port = match family {
        APPLE_AF_INET | APPLE_AF_INET6 => u16::from_be_bytes([bytes[2], bytes[3]]),
        _ => 0,
    };
    allocate_endpoint(EndpointKind::Address {
        apple_sockaddr: bytes,
        port,
    })
}

extern "C" fn endpoint_create_unix(path: *const libc::c_char) -> Id {
    let Some(path_text) = read_cstring(path) else {
        return 0;
    };
    let path_bytes = path_text.as_bytes();
    if path_bytes.is_empty() || path_bytes.len() > SOCKADDR_UN_MAX_PATH_BYTES {
        return 0;
    }
    let total_length = SOCKADDR_UN_HEADER_LENGTH + path_bytes.len() + 1;
    let mut sockaddr_bytes = Vec::with_capacity(total_length);
    sockaddr_bytes.push(total_length as u8);
    sockaddr_bytes.push(APPLE_AF_UNIX);
    sockaddr_bytes.extend_from_slice(path_bytes);
    sockaddr_bytes.push(0);
    allocate_endpoint(EndpointKind::Address {
        apple_sockaddr: sockaddr_bytes,
        port: 0,
    })
}

extern "C" fn endpoint_create_bonjour_service(
    name: *const libc::c_char,
    service_type: *const libc::c_char,
    domain: *const libc::c_char,
) -> Id {
    let (Some(name_text), Some(type_text)) = (read_cstring(name), read_cstring(service_type)) else {
        return 0;
    };
    let domain_text = read_cstring(domain)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "local.".to_string());
    create_bonjour_endpoint_rust(&name_text, &type_text, &domain_text)
}

extern "C" fn endpoint_get_type(endpoint: Id) -> i32 {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(ENDPOINT_TYPE_INVALID, |state| match state.kind {
            _ if state.web_address.is_some() => ENDPOINT_TYPE_URL,
            EndpointKind::Address { .. } => ENDPOINT_TYPE_ADDRESS,
            EndpointKind::Host { .. } => ENDPOINT_TYPE_HOST,
            EndpointKind::BonjourService { .. } => ENDPOINT_TYPE_BONJOUR_SERVICE,
        })
}

extern "C" fn endpoint_get_hostname(endpoint: Id) -> *const libc::c_char {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(std::ptr::null(), |state| match &state.kind {
            EndpointKind::Host { hostname, .. } => hostname.as_ptr(),
            _ => state
                .address_text
                .as_ref()
                .map_or(std::ptr::null(), |text| text.as_ptr()),
        })
}

extern "C" fn endpoint_get_url(endpoint: Id) -> *const libc::c_char {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .and_then(|state| state.web_address.as_ref())
        .map_or(std::ptr::null(), |known| known.text.as_ptr())
}

extern "C" fn endpoint_copy_port_string(endpoint: Id) -> *mut libc::c_char {
    allocate_cstring(&endpoint_get_port(endpoint).to_string())
}

extern "C" fn endpoint_get_port(endpoint: Id) -> u16 {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(0, |state| match &state.kind {
            EndpointKind::Address { port, .. } | EndpointKind::Host { port, .. } => *port,
            EndpointKind::BonjourService { .. } => 0,
        })
}

extern "C" fn endpoint_get_address(endpoint: Id) -> *const u8 {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(std::ptr::null(), |state| match &state.kind {
            EndpointKind::Address { apple_sockaddr, .. } => apple_sockaddr.as_ptr(),
            _ => std::ptr::null(),
        })
}

extern "C" fn endpoint_copy_address_string(endpoint: Id) -> *mut libc::c_char {
    let formatted = {
        let table = endpoints().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get(&endpoint).and_then(|state| match &state.kind {
            EndpointKind::Address { apple_sockaddr, .. } => format_apple_sockaddr(apple_sockaddr),
            _ => None,
        })
    };
    formatted.map_or(std::ptr::null_mut(), |text| allocate_cstring(&text))
}

extern "C" fn endpoint_get_bonjour_service_name(endpoint: Id) -> *const libc::c_char {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(std::ptr::null(), |state| match &state.kind {
            EndpointKind::BonjourService { name, .. } => name.as_ptr(),
            _ => std::ptr::null(),
        })
}

extern "C" fn endpoint_get_bonjour_service_type(endpoint: Id) -> *const libc::c_char {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(std::ptr::null(), |state| match &state.kind {
            EndpointKind::BonjourService { service_type, .. } => service_type.as_ptr(),
            _ => std::ptr::null(),
        })
}

extern "C" fn endpoint_get_bonjour_service_domain(endpoint: Id) -> *const libc::c_char {
    endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(std::ptr::null(), |state| match &state.kind {
            EndpointKind::BonjourService { domain, .. } => domain.as_ptr(),
            _ => std::ptr::null(),
        })
}

extern "C" fn endpoint_set_interface(endpoint: Id, interface: Id) {
    if interface != 0 {
        counted::retain(interface);
    }
    let previous = {
        let mut table = endpoints().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&endpoint) {
            Some(state) => std::mem::replace(&mut state.interface, interface),
            None => interface,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn endpoint_copy_interface(endpoint: Id) -> Id {
    let interface = endpoints()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&endpoint)
        .map_or(0, |state| state.interface);
    if interface != 0 {
        counted::retain(interface);
    }
    interface
}

fn format_apple_sockaddr(bytes: &[u8]) -> Option<String> {
    if let Some(socket_address) = apple_bytes_to_socket_address(bytes) {
        let scope = match socket_address {
            SocketAddr::V6(address) if address.scope_id() != 0 => interface_name(address.scope_id()),
            _ => None,
        };
        let address = socket_address.ip();
        return Some(scope.map_or_else(|| address.to_string(), |scope| format!("{address}%{scope}")));
    }
    apple_bytes_to_unix_path(bytes)
}

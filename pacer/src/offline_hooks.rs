//! 64-bit native POSIX socket, DNS, TLS, and curl hook dispatcher for `pacer`.
//!
//! Used by `hooks.rs` to patch game-library GOT/PLT slots and `dlsym` lookups in 64-bit Android
//! games. In `Off` mode every hook performs one lock-free atomic check and calls the real library
//! function directly; in `Record` and `Offline` modes it delegates to `gamebridge_offline::socket_http`
//! and `offline_native_hooks.rs` (for `libssl` and `libcurl`).
//!
//! Main parts, in order: hooked symbol table and slot swapper (`wants`, `swap`, `real`), POSIX
//! socket hooks (`socket`, `connect`, `close`, `dup`, `dup2`, options), and DNS stand-ins.

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::socket_http;

use super::offline_native_hooks::{
    hook_curl_easy_cleanup, hook_curl_easy_getinfo, hook_curl_easy_init, hook_curl_easy_perform, hook_curl_easy_setopt,
    hook_ssl_connect, hook_ssl_ctrl, hook_ssl_free, hook_ssl_read, hook_ssl_set_sni, hook_ssl_write,
};

const SYMBOLS: &[&str] = &[
    "socket",
    "connect",
    "close",
    "dup",
    "dup2",
    "getsockopt",
    "setsockopt",
    "getpeername",
    "getaddrinfo",
    "freeaddrinfo",
    "gethostbyname",
    "SSL_set_tlsext_host_name",
    "SSL_ctrl",
    "SSL_connect",
    "SSL_read",
    "SSL_write",
    "SSL_free",
    "curl_easy_init",
    "curl_easy_setopt",
    "curl_easy_perform",
    "curl_easy_getinfo",
    "curl_easy_cleanup",
];

const INDEX_SOCKET: usize = 0;
const INDEX_CONNECT: usize = 1;
const INDEX_CLOSE: usize = 2;
const INDEX_DUP: usize = 3;
const INDEX_DUP2: usize = 4;
const INDEX_GETSOCKOPT: usize = 5;
const INDEX_SETSOCKOPT: usize = 6;
const INDEX_GETPEERNAME: usize = 7;
const INDEX_GETADDRINFO: usize = 8;
const INDEX_FREEADDRINFO: usize = 9;
const INDEX_GETHOSTBYNAME: usize = 10;
pub(super) const INDEX_SSL_SET_SNI: usize = 11;
pub(super) const INDEX_SSL_CTRL: usize = 12;
pub(super) const INDEX_SSL_CONNECT: usize = 13;
pub(super) const INDEX_SSL_READ: usize = 14;
pub(super) const INDEX_SSL_WRITE: usize = 15;
pub(super) const INDEX_SSL_FREE: usize = 16;
pub(super) const INDEX_CURL_INIT: usize = 17;
pub(super) const INDEX_CURL_SETOPT: usize = 18;
pub(super) const INDEX_CURL_PERFORM: usize = 19;
pub(super) const INDEX_CURL_GETINFO: usize = 20;
pub(super) const INDEX_CURL_CLEANUP: usize = 21;

static REAL: [AtomicUsize; 22] = [const { AtomicUsize::new(0) }; 22];

fn synthetic_addrinfos() -> &'static Mutex<HashSet<usize>> {
    static SET: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

/// True when `symbol` is one of the native network/TLS/curl functions hooked by the offline layer.
pub fn wants(symbol: &str) -> bool {
    symbol_index(symbol).is_some()
}

/// Remembers `found` as the real implementation for `symbol` and returns our replacement address.
pub fn swap(symbol: &str, found: usize) -> Option<usize> {
    let slot = symbol_index(symbol)?;
    let replacement = replacement_address(slot);
    if found == 0 || found == replacement {
        return None;
    }
    match REAL[slot].compare_exchange(0, found, Ordering::SeqCst, Ordering::SeqCst) {
        Ok(_) => Some(replacement),
        Err(known) if known == found => Some(replacement),
        Err(_) => None,
    }
}

fn symbol_index(symbol: &str) -> Option<usize> {
    SYMBOLS.iter().position(|known| *known == symbol)
}

fn replacement_address(slot: usize) -> usize {
    match slot {
        INDEX_SOCKET => hook_socket as *const () as usize,
        INDEX_CONNECT => hook_connect as *const () as usize,
        INDEX_CLOSE => hook_close as *const () as usize,
        INDEX_DUP => hook_dup as *const () as usize,
        INDEX_DUP2 => hook_dup2 as *const () as usize,
        INDEX_GETSOCKOPT => hook_getsockopt as *const () as usize,
        INDEX_SETSOCKOPT => hook_setsockopt as *const () as usize,
        INDEX_GETPEERNAME => hook_getpeername as *const () as usize,
        INDEX_GETADDRINFO => hook_getaddrinfo as *const () as usize,
        INDEX_FREEADDRINFO => hook_freeaddrinfo as *const () as usize,
        INDEX_GETHOSTBYNAME => hook_gethostbyname as *const () as usize,
        INDEX_SSL_SET_SNI => hook_ssl_set_sni as *const () as usize,
        INDEX_SSL_CTRL => hook_ssl_ctrl as *const () as usize,
        INDEX_SSL_CONNECT => hook_ssl_connect as *const () as usize,
        INDEX_SSL_READ => hook_ssl_read as *const () as usize,
        INDEX_SSL_WRITE => hook_ssl_write as *const () as usize,
        INDEX_SSL_FREE => hook_ssl_free as *const () as usize,
        INDEX_CURL_INIT => hook_curl_easy_init as *const () as usize,
        INDEX_CURL_SETOPT => hook_curl_easy_setopt as *const () as usize,
        INDEX_CURL_PERFORM => hook_curl_easy_perform as *const () as usize,
        INDEX_CURL_GETINFO => hook_curl_easy_getinfo as *const () as usize,
        INDEX_CURL_CLEANUP => hook_curl_easy_cleanup as *const () as usize,
        _ => unreachable!(),
    }
}

pub(super) fn has_real(slot: usize) -> bool {
    REAL[slot].load(Ordering::SeqCst) != 0
}

pub(super) fn real<T: Copy>(slot: usize) -> T {
    let address = REAL[slot].load(Ordering::SeqCst);
    assert!(address != 0, "offline hook {} used before bound", SYMBOLS[slot]);
    unsafe { std::mem::transmute_copy(&address) }
}

#[cfg(target_os = "android")]
fn set_errno(code: c_int) {
    unsafe { *libc::__errno() = code };
}

#[cfg(not(target_os = "android"))]
fn set_errno(code: c_int) {
    unsafe { *libc::__errno_location() = code };
}

// ---- POSIX Socket & DNS Hooks ----

extern "C" fn hook_socket(domain: c_int, socket_type: c_int, protocol: c_int) -> c_int {
    if let Some(descriptor) = socket_http::create_offline_socket(domain, socket_type) {
        return descriptor;
    }
    let call: extern "C" fn(c_int, c_int, c_int) -> c_int = real(INDEX_SOCKET);
    call(domain, socket_type, protocol)
}

extern "C" fn hook_connect(descriptor: c_int, address: *const libc::sockaddr, length: libc::socklen_t) -> c_int {
    if socket_http::is_offline_socket(descriptor) {
        let Some((ipv4, port)) = extract_ipv4_port(address, length) else {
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
    let call: extern "C" fn(c_int, *const libc::sockaddr, libc::socklen_t) -> c_int = real(INDEX_CONNECT);
    call(descriptor, address, length)
}

extern "C" fn hook_close(descriptor: c_int) -> c_int {
    socket_http::close_offline_socket(descriptor);
    let call: extern "C" fn(c_int) -> c_int = real(INDEX_CLOSE);
    call(descriptor)
}

extern "C" fn hook_dup(old_descriptor: c_int) -> c_int {
    let call: extern "C" fn(c_int) -> c_int = real(INDEX_DUP);
    let duplicated = call(old_descriptor);
    if duplicated >= 0 {
        socket_http::duplicate_offline_socket(old_descriptor, duplicated);
    }
    duplicated
}

extern "C" fn hook_dup2(old_descriptor: c_int, new_descriptor: c_int) -> c_int {
    let call: extern "C" fn(c_int, c_int) -> c_int = real(INDEX_DUP2);
    let duplicated = call(old_descriptor, new_descriptor);
    if duplicated >= 0 {
        socket_http::duplicate_offline_socket(old_descriptor, duplicated);
    }
    duplicated
}

extern "C" fn hook_getsockopt(
    descriptor: c_int,
    level: c_int,
    option_name: c_int,
    option_value: *mut c_void,
    option_length: *mut libc::socklen_t,
) -> c_int {
    if level == libc::SOL_SOCKET && option_name == libc::SO_ERROR {
        if let Some(error_code) = socket_http::take_offline_socket_error(descriptor) {
            if !option_value.is_null() {
                unsafe { *(option_value as *mut c_int) = error_code };
            }
            if !option_length.is_null() {
                unsafe { *option_length = std::mem::size_of::<c_int>() as libc::socklen_t };
            }
            return 0;
        }
    }
    let call: extern "C" fn(c_int, c_int, c_int, *mut c_void, *mut libc::socklen_t) -> c_int = real(INDEX_GETSOCKOPT);
    call(descriptor, level, option_name, option_value, option_length)
}

extern "C" fn hook_setsockopt(
    descriptor: c_int,
    level: c_int,
    option_name: c_int,
    option_value: *const c_void,
    option_length: libc::socklen_t,
) -> c_int {
    if level == libc::IPPROTO_TCP && socket_http::is_offline_socket(descriptor) {
        return 0;
    }
    let call: extern "C" fn(c_int, c_int, c_int, *const c_void, libc::socklen_t) -> c_int = real(INDEX_SETSOCKOPT);
    call(descriptor, level, option_name, option_value, option_length)
}

extern "C" fn hook_getpeername(descriptor: c_int, address: *mut libc::sockaddr, length: *mut libc::socklen_t) -> c_int {
    if let Some((ipv4, port)) = socket_http::offline_peer_address(descriptor) {
        if !address.is_null() && !length.is_null() {
            let mut sockaddr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
            sockaddr.sin_port = port.to_be();
            sockaddr.sin_addr = libc::in_addr {
                s_addr: u32::from_ne_bytes(ipv4),
            };
            let size = std::mem::size_of::<libc::sockaddr_in>();
            let capacity = unsafe { *length } as usize;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (&sockaddr as *const libc::sockaddr_in).cast::<u8>(),
                    address.cast::<u8>(),
                    size.min(capacity),
                );
                *length = size as libc::socklen_t;
            }
            return 0;
        }
    }
    let call: extern "C" fn(c_int, *mut libc::sockaddr, *mut libc::socklen_t) -> c_int = real(INDEX_GETPEERNAME);
    call(descriptor, address, length)
}

extern "C" fn hook_getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const libc::addrinfo,
    result: *mut *mut libc::addrinfo,
) -> c_int {
    if socket_http::offline_sockets_active() && !node.is_null() && !result.is_null() {
        if let Ok(hostname) = unsafe { CStr::from_ptr(node) }.to_str() {
            if !hostname.is_empty() {
                let Some(ipv4) = socket_http::resolve_synthetic_host(hostname) else {
                    return libc::EAI_NONAME;
                };
                let port = parse_service(service);
                let mut sockaddr: Box<libc::sockaddr_in> = Box::new(unsafe { std::mem::zeroed() });
                sockaddr.sin_family = libc::AF_INET as libc::sa_family_t;
                sockaddr.sin_port = port.to_be();
                sockaddr.sin_addr = libc::in_addr {
                    s_addr: u32::from_ne_bytes(ipv4),
                };
                let sockaddr_pointer = Box::into_raw(sockaddr);
                let mut info: Box<libc::addrinfo> = Box::new(unsafe { std::mem::zeroed() });
                info.ai_family = libc::AF_INET;
                info.ai_socktype = libc::SOCK_STREAM;
                info.ai_protocol = libc::IPPROTO_TCP;
                info.ai_addrlen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
                info.ai_addr = sockaddr_pointer.cast();
                let info_pointer = Box::into_raw(info);
                synthetic_addrinfos()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(info_pointer as usize);
                unsafe { *result = info_pointer };
                return 0;
            }
        }
    }
    let call: extern "C" fn(*const c_char, *const c_char, *const libc::addrinfo, *mut *mut libc::addrinfo) -> c_int =
        real(INDEX_GETADDRINFO);
    call(node, service, hints, result)
}

extern "C" fn hook_freeaddrinfo(list: *mut libc::addrinfo) {
    if !list.is_null() {
        let owned = synthetic_addrinfos()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&(list as usize));
        if owned {
            unsafe {
                let boxed = Box::from_raw(list);
                if !boxed.ai_addr.is_null() {
                    let _ = Box::from_raw(boxed.ai_addr as *mut libc::sockaddr_in);
                }
            }
            return;
        }
    }
    let call: extern "C" fn(*mut libc::addrinfo) = real(INDEX_FREEADDRINFO);
    call(list)
}

extern "C" fn hook_gethostbyname(name: *const c_char) -> *mut libc::hostent {
    if socket_http::offline_sockets_active() && !name.is_null() {
        if let Ok(hostname) = unsafe { CStr::from_ptr(name) }.to_str() {
            if socket_http::resolve_synthetic_host(hostname).is_none() {
                return std::ptr::null_mut();
            }
        }
    }
    let call: extern "C" fn(*const c_char) -> *mut libc::hostent = real(INDEX_GETHOSTBYNAME);
    call(name)
}

fn extract_ipv4_port(address: *const libc::sockaddr, length: libc::socklen_t) -> Option<([u8; 4], u16)> {
    if address.is_null() || (length as usize) < 8 {
        return None;
    }
    let family = unsafe { (*address).sa_family } as c_int;
    if family == libc::AF_INET && (length as usize) >= std::mem::size_of::<libc::sockaddr_in>() {
        let ipv4_address = unsafe { &*(address as *const libc::sockaddr_in) };
        let octets = ipv4_address.sin_addr.s_addr.to_ne_bytes();
        let port = u16::from_be(ipv4_address.sin_port);
        return Some((octets, port));
    }
    if family == libc::AF_INET6 && (length as usize) >= std::mem::size_of::<libc::sockaddr_in6>() {
        let ipv6_address = unsafe { &*(address as *const libc::sockaddr_in6) };
        let bytes = ipv6_address.sin6_addr.s6_addr;
        if bytes[..10] == [0; 10] && bytes[10] == 0xFF && bytes[11] == 0xFF {
            let port = u16::from_be(ipv6_address.sin6_port);
            return Some(([bytes[12], bytes[13], bytes[14], bytes[15]], port));
        }
    }
    None
}

fn parse_service(service: *const c_char) -> u16 {
    if service.is_null() {
        return 80;
    }
    let Ok(text) = unsafe { CStr::from_ptr(service) }.to_str() else {
        return 80;
    };
    if let Ok(port) = text.trim().parse::<u16>() {
        return port;
    }
    if text.trim().eq_ignore_ascii_case("https") {
        443
    } else {
        80
    }
}

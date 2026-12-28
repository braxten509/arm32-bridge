//! Apple offline name resolution and text-to-address conversion stand-ins.
//!
//! Used by `super::register`, `super::net_tests`, and `crate::iphone_32bit::net`. Uses
//! `super::addresses` for socket-address conversion and offline logging, `super::lookup_errors` for
//! `h_errno`, `crate::loader::symbols`
//! for registration, and `crate::loader::varargs::write_bounded` for `getnameinfo` output.
//!
//! Main parts, in order: host C imports, Apple flag/error constants, `AppleAddrinfo`/`Hints`/
//! `AddressEntry` types, `register`, crate-internal lookup functions, and private helpers.

use gamebridge_offline::{global_mode, socket_http, OfflineMode};

use super::addresses::{
    apple_family, host_address, host_family, is_localhost_address, log_once, loopback_number, set_errno,
    write_apple_address, HostAddress, APPLE_AF_INET6, IPV6_ADDRESS_BYTES,
};
use super::lookup_errors::{note_not_found, note_system_error};
use crate::loader::symbols::Registry;
use std::ffi::CStr;

extern "C" {
    fn gethostbyname(name: *const libc::c_char) -> usize;
    fn inet_addr(text: *const libc::c_char) -> u32;
    fn inet_aton(text: *const libc::c_char, out: *mut u32) -> i32;
    fn inet_ntoa(address: u32) -> usize;
    fn inet_ntop(family: i32, source: *const u8, out: *mut libc::c_char, size: u32) -> usize;
    fn inet_pton(family: i32, text: *const libc::c_char, out: *mut u8) -> i32;
    fn gethostbyaddr(address: *const libc::c_void, length: u32, family: i32) -> *const libc::hostent;
}

const APPLE_AI_NUMERICHOST: i32 = 0x4;
const APPLE_EAI_ADDRFAMILY: i32 = 1;
const APPLE_EAI_AGAIN: i32 = 2;
const APPLE_EAI_BADFLAGS: i32 = 3;
const APPLE_EAI_FAIL: i32 = 4;
const APPLE_EAI_FAMILY: i32 = 5;
const APPLE_EAI_MEMORY: i32 = 6;
const APPLE_EAI_NODATA: i32 = 7;
const APPLE_EAI_NONAME: i32 = 8;
const APPLE_EAI_SERVICE: i32 = 9;
const APPLE_EAI_SOCKTYPE: i32 = 10;
const APPLE_EAI_SYSTEM: i32 = 11;
const APPLE_EAI_OVERFLOW: i32 = 14;
const LINUX_EAI_NODATA: i32 = -5;
const LINUX_EAI_ADDRFAMILY: i32 = -9;
const ADDRESS_STORAGE_CAPACITY: usize = 128;
const LOCALHOST_NAME_WITH_NUL: u32 = 10;

const APPLE_ADDRESS_INFO_FLAGS: [(i32, i32); 7] = [
    (0x1, libc::AI_PASSIVE),
    (0x2, libc::AI_CANONNAME),
    (APPLE_AI_NUMERICHOST, libc::AI_NUMERICHOST),
    (0x100, libc::AI_ALL),
    (0x400, libc::AI_ADDRCONFIG),
    (0x800, libc::AI_V4MAPPED),
    (0x1000, libc::AI_NUMERICSERV),
];

const APPLE_NAME_INFO_FLAGS: [(i32, i32); 5] = [
    (0x1, libc::NI_NOFQDN),
    (0x2, libc::NI_NUMERICHOST),
    (0x4, libc::NI_NAMEREQD),
    (0x8, libc::NI_NUMERICSERV),
    (0x10, libc::NI_DGRAM),
];

/// Apple's `addrinfo` C layout (`addrlen` precedes `canonname` and `addr`, unlike Linux).
#[repr(C)]
pub(crate) struct AppleAddrinfo {
    pub(super) flags: i32,
    pub(super) family: i32,
    pub(super) socktype: i32,
    pub(super) protocol: i32,
    pub(super) addrlen: u32,
    pub(super) canonname: *mut libc::c_char,
    pub(super) addr: *mut u8,
    pub(super) next: *mut AppleAddrinfo,
}

/// Address lookup hints already in Apple's numbering (`30` for IPv6).
#[derive(Clone, Copy)]
pub(crate) struct Hints {
    pub flags: i32,
    pub family: i32,
    pub socktype: i32,
    pub protocol: i32,
}

/// One resolved address entry in Apple's format, shared between 64-bit and 32-bit callers.
pub(crate) struct AddressEntry {
    pub flags: i32,
    pub family: i32,
    pub socktype: i32,
    pub protocol: i32,
    pub address: Vec<u8>,
    /// Canonical host name with trailing NUL byte, ready to copy into guest memory.
    pub canonname: Option<Vec<u8>>,
}

/// Registers name-lookup and address-formatting functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("getaddrinfo", ios_getaddrinfo as usize);
    registry.function("freeaddrinfo", ios_freeaddrinfo as usize);
    registry.function("gai_strerror", ios_gai_strerror as usize);
    registry.function("getnameinfo", ios_getnameinfo as usize);
    registry.function("gethostbyname", ios_gethostbyname as usize);
    registry.function("gethostbyaddr", ios_gethostbyaddr as usize);
    registry.function("inet_addr", inet_addr as usize);
    registry.function("inet_aton", inet_aton as usize);
    registry.function("inet_ntoa", inet_ntoa as usize);
    registry.function("inet_ntop", ios_inet_ntop as usize);
    registry.function("inet_pton", ios_inet_pton as usize);
}

/// Converts a host `getaddrinfo`/`getnameinfo` error code into Apple's numbering.
pub(crate) fn apple_lookup_error(host: i32) -> i32 {
    match host {
        0 => 0,
        libc::EAI_AGAIN => APPLE_EAI_AGAIN,
        libc::EAI_BADFLAGS => APPLE_EAI_BADFLAGS,
        libc::EAI_FAIL => APPLE_EAI_FAIL,
        libc::EAI_FAMILY => APPLE_EAI_FAMILY,
        libc::EAI_MEMORY => APPLE_EAI_MEMORY,
        libc::EAI_NONAME => APPLE_EAI_NONAME,
        libc::EAI_SERVICE => APPLE_EAI_SERVICE,
        libc::EAI_SOCKTYPE => APPLE_EAI_SOCKTYPE,
        libc::EAI_SYSTEM => APPLE_EAI_SYSTEM,
        libc::EAI_OVERFLOW => APPLE_EAI_OVERFLOW,
        other if other > 0 => other,
        LINUX_EAI_NODATA => APPLE_EAI_NODATA,
        LINUX_EAI_ADDRFAMILY => APPLE_EAI_ADDRFAMILY,
        _ => APPLE_EAI_FAIL,
    }
}

/// Resolves hostnames using synthetic offline IPs in Offline mode, live DNS in Record and Online mode, or loopback-only in Off mode.
pub(crate) extern "C" fn ios_gethostbyname(name: *const libc::c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let mut number = 0u32;
    let text = unsafe { CStr::from_ptr(name) }.to_bytes();
    let ask_system = || {
        let entry = unsafe { gethostbyname(name) };
        if entry == 0 {
            note_system_error();
        }
        entry
    };
    if is_localhost(text) || unsafe { inet_aton(name, &mut number) } != 0 {
        return ask_system();
    }
    match global_mode() {
        OfflineMode::Record | OfflineMode::Online => ask_system(),
        OfflineMode::Offline => {
            let hostname = String::from_utf8_lossy(text);
            let Some(ipv4) = socket_http::resolve_synthetic_host(&hostname) else {
                note_not_found();
                return 0;
            };
            host_entry(&hostname, libc::AF_INET, &ipv4)
        }
        OfflineMode::Off => {
            log_once("gethostbyname", "of a name: answered 'not found' (offline)");
            note_not_found();
            0
        }
    }
}

/// The name of an address: `localhost` for this device's, the name a synthetic offline address
/// was made for, live reverse DNS in Record and Online mode; otherwise null (not found).
unsafe extern "C" fn ios_gethostbyaddr(address: *const u8, length: u32, family: i32) -> usize {
    let size = match family {
        libc::AF_INET => 4,
        APPLE_AF_INET6 => IPV6_ADDRESS_BYTES,
        _ => {
            set_errno(libc::EAFNOSUPPORT);
            return 0;
        }
    };
    if address.is_null() || length as usize != size {
        set_errno(libc::EINVAL);
        return 0;
    }
    // Copied: the game may pass the address inside this thread's last answer, which is filled anew below.
    let mut copy = [0u8; IPV6_ADDRESS_BYTES];
    copy[..size].copy_from_slice(std::slice::from_raw_parts(address, size));
    let bytes = &copy[..size];
    let name = if bytes == loopback_number(size) {
        Some("localhost".to_string())
    } else if global_mode().reaches_internet() {
        let entry = gethostbyaddr(address.cast(), length, host_family(family));
        entry
            .as_ref()
            .map(|entry| CStr::from_ptr(entry.h_name).to_string_lossy().into_owned())
    } else {
        <[u8; 4]>::try_from(bytes)
            .ok()
            .and_then(socket_http::lookup_synthetic_host)
    };
    match name {
        Some(name) => host_entry(&name, family, bytes),
        None => {
            log_once("gethostbyaddr", "of an address: answered 'not found' (offline)");
            note_not_found();
            0
        }
    }
}

pub(crate) extern "C" fn ios_getaddrinfo(
    node: *const libc::c_char,
    service: *const libc::c_char,
    hints: *const AppleAddrinfo,
    output: *mut *mut AppleAddrinfo,
) -> i32 {
    let hints = unsafe { hints.as_ref() }.map(|input| Hints {
        flags: input.flags,
        family: input.family,
        socktype: input.socktype,
        protocol: input.protocol,
    });
    match find_addresses(node, service, hints) {
        Ok(entries) => {
            unsafe { *output = host_chain(&entries) };
            0
        }
        Err(error) => apple_lookup_error(error),
    }
}

/// Runs an offline `getaddrinfo` lookup and returns Apple-formatted entries or a host error code.
///
/// Both 64-bit games (`ios_getaddrinfo`) and 32-bit games (`crate::iphone_32bit::net`) share this
/// function so offline rules and address conversions live in one place.
pub(crate) fn find_addresses(
    node: *const libc::c_char,
    service: *const libc::c_char,
    hints: Option<Hints>,
) -> Result<Vec<AddressEntry>, i32> {
    let mut host_hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    let apple_flags = hints.map_or(0, |input| input.flags);
    if let Some(hints) = hints {
        host_hints.ai_flags = APPLE_ADDRESS_INFO_FLAGS
            .iter()
            .filter(|(apple_flag, _)| hints.flags & apple_flag != 0)
            .fold(0, |flags, (_, host_flag)| flags | host_flag);
        host_hints.ai_family = host_family(hints.family);
        host_hints.ai_socktype = hints.socktype;
        host_hints.ai_protocol = hints.protocol;
    } else {
        host_hints.ai_flags = libc::AI_V4MAPPED | libc::AI_ADDRCONFIG;
    }
    let mode = global_mode();
    let localhost = !node.is_null() && is_localhost(unsafe { CStr::from_ptr(node) }.to_bytes());
    if !localhost && mode.reaches_internet() {
        return host_lookup(node, service, &host_hints, apple_flags);
    }
    // Offline/Off: only numeric hosts go to the host resolver so we never query real DNS.
    host_hints.ai_flags |= libc::AI_NUMERICHOST;
    if !localhost {
        let result = host_lookup(node, service, &host_hints, apple_flags);
        if result.is_ok() {
            return result;
        }
        if mode == OfflineMode::Offline && !node.is_null() && apple_flags & APPLE_AI_NUMERICHOST == 0 {
            let hostname = unsafe { CStr::from_ptr(node) }.to_string_lossy();
            if let Some(ipv4) = socket_http::resolve_synthetic_host(&hostname) {
                let port = parse_service_port(service);
                let mut address = vec![0u8; 16];
                address[0] = 16;
                address[1] = libc::AF_INET as u8;
                address[2..4].copy_from_slice(&port.to_be_bytes());
                address[4..8].copy_from_slice(&ipv4);
                let mut canon = hostname.as_bytes().to_vec();
                canon.push(0);
                return Ok(vec![AddressEntry {
                    flags: apple_flags,
                    family: libc::AF_INET,
                    socktype: if host_hints.ai_socktype != 0 {
                        host_hints.ai_socktype
                    } else {
                        libc::SOCK_STREAM
                    },
                    protocol: if host_hints.ai_protocol != 0 {
                        host_hints.ai_protocol
                    } else {
                        libc::IPPROTO_TCP
                    },
                    address,
                    canonname: Some(canon),
                }]);
            }
            return Err(libc::EAI_NONAME);
        }
        if matches!(result, Err(error) if error == libc::EAI_NONAME) && apple_flags & APPLE_AI_NUMERICHOST == 0 {
            log_once("getaddrinfo", "of a name: answered 'not known' (offline)");
        }
        return result;
    }
    // "localhost" returns this device's loopback addresses (IPv6 first, matching Apple).
    host_hints.ai_flags &= !libc::AI_ADDRCONFIG;
    let numbers: &[&CStr] = match host_hints.ai_family {
        libc::AF_INET => &[c"127.0.0.1"],
        libc::AF_INET6 => &[c"::1"],
        _ => &[c"::1", c"127.0.0.1"],
    };
    let mut entries = Vec::new();
    let mut first_error = None;
    for number in numbers {
        match host_lookup(number.as_ptr(), service, &host_hints, apple_flags) {
            Ok(mut list) => entries.append(&mut list),
            Err(error) => first_error = first_error.or(Some(error)),
        }
    }
    if entries.is_empty() {
        if let Some(error) = first_error {
            return Err(error);
        }
    }
    Ok(entries)
}

/// Formats an Apple socket address as a host/service string without performing network DNS queries.
///
/// Exact loopback addresses (`127.0.0.1` and `::1`) report `"localhost"` unless numeric output was
/// requested; all other addresses return numeric text or `EAI_NONAME` when `NI_NAMEREQD` is set.
pub(crate) extern "C" fn ios_getnameinfo(
    address: *const u8,
    length: u32,
    host: *mut libc::c_char,
    host_length: u32,
    service: *mut libc::c_char,
    service_length: u32,
    flags: i32,
) -> i32 {
    let Some(converted) = (unsafe { host_address(address, length) }) else {
        return APPLE_EAI_FAMILY;
    };
    let host_flags = APPLE_NAME_INFO_FLAGS
        .iter()
        .filter(|(apple_flag, _)| flags & apple_flag != 0)
        .fold(0, |combined, (_, host_flag)| combined | host_flag);
    let wants_name = !host.is_null() && host_length > 0 && host_flags & libc::NI_NUMERICHOST == 0;
    if wants_name && is_localhost_address(&converted) {
        if !service.is_null() && service_length > 0 {
            let error = unsafe {
                libc::getnameinfo(
                    converted.pointer(),
                    converted.length,
                    std::ptr::null_mut(),
                    0,
                    service,
                    service_length as _,
                    host_flags | libc::NI_NUMERICHOST,
                )
            };
            if error != 0 {
                return apple_lookup_error(error);
            }
        }
        if host_length < LOCALHOST_NAME_WITH_NUL {
            return APPLE_EAI_OVERFLOW;
        }
        unsafe { crate::loader::varargs::write_bounded(host, host_length as usize, b"localhost") };
        return 0;
    }
    if wants_name && host_flags & libc::NI_NAMEREQD != 0 {
        log_once(
            "getnameinfo",
            "asking a name for an address: answered 'not known' (offline)",
        );
        return APPLE_EAI_NONAME;
    }
    let error = unsafe {
        libc::getnameinfo(
            converted.pointer(),
            converted.length,
            host,
            host_length as _,
            service,
            service_length as _,
            host_flags | libc::NI_NUMERICHOST,
        )
    };
    apple_lookup_error(error)
}

pub(crate) extern "C" fn ios_inet_ntop(family: i32, source: *const u8, output: *mut libc::c_char, size: u32) -> usize {
    unsafe { inet_ntop(host_family(family), source, output, size) }
}

pub(crate) extern "C" fn ios_inet_pton(family: i32, text: *const libc::c_char, output: *mut u8) -> i32 {
    unsafe { inet_pton(host_family(family), text, output) }
}

pub(super) extern "C" fn ios_freeaddrinfo(mut list: *mut AppleAddrinfo) {
    while !list.is_null() {
        unsafe {
            let next = (*list).next;
            libc::free((*list).canonname as *mut _);
            libc::free(list as *mut _);
            list = next;
        }
    }
}

/// Reports whether `name` is `"localhost"` in any ASCII case, with or without a trailing dot.
fn is_localhost(name: &[u8]) -> bool {
    let name = name.strip_suffix(b".").unwrap_or(name);
    name.eq_ignore_ascii_case(b"localhost")
}

/// Allocates a linked list of `AppleAddrinfo` nodes on the host heap for `entries`.
fn host_chain(entries: &[AddressEntry]) -> *mut AppleAddrinfo {
    let mut head: *mut AppleAddrinfo = std::ptr::null_mut();
    let mut tail: *mut *mut AppleAddrinfo = &mut head;
    for entry in entries {
        unsafe {
            let node =
                libc::calloc(1, std::mem::size_of::<AppleAddrinfo>() + ADDRESS_STORAGE_CAPACITY) as *mut AppleAddrinfo;
            let place = (node as *mut u8).add(std::mem::size_of::<AppleAddrinfo>());
            std::ptr::copy_nonoverlapping(
                entry.address.as_ptr(),
                place,
                entry.address.len().min(ADDRESS_STORAGE_CAPACITY),
            );
            (*node).flags = entry.flags;
            (*node).family = entry.family;
            (*node).socktype = entry.socktype;
            (*node).protocol = entry.protocol;
            (*node).addrlen = entry.address.len() as u32;
            (*node).addr = place;
            (*node).canonname = match &entry.canonname {
                Some(name) => libc::strdup(name.as_ptr() as *const libc::c_char),
                None => std::ptr::null_mut(),
            };
            *tail = node;
            tail = &mut (*node).next;
        }
    }
    head
}

/// Runs the host `getaddrinfo` and copies its results into Apple-formatted `AddressEntry` items.
fn host_lookup(
    node: *const libc::c_char,
    service: *const libc::c_char,
    hints: &libc::addrinfo,
    apple_flags: i32,
) -> Result<Vec<AddressEntry>, i32> {
    let mut found: *mut libc::addrinfo = std::ptr::null_mut();
    let error = unsafe { libc::getaddrinfo(node, service, hints, &mut found) };
    if error != 0 {
        return Err(error);
    }
    let mut entries = Vec::new();
    let mut cursor = found;
    while let Some(entry) = unsafe { cursor.as_ref() } {
        let mut host = HostAddress::empty();
        let size = (entry.ai_addrlen as usize).min(std::mem::size_of::<libc::sockaddr_storage>());
        if !entry.ai_addr.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(entry.ai_addr as *const u8, host.pointer_mut() as *mut u8, size) };
        }
        host.length = size as u32;
        let mut place = [0u8; ADDRESS_STORAGE_CAPACITY];
        let mut room = ADDRESS_STORAGE_CAPACITY as u32;
        unsafe { write_apple_address(&host, place.as_mut_ptr(), &mut room) };
        entries.push(AddressEntry {
            flags: apple_flags,
            family: apple_family(entry.ai_family),
            socktype: entry.ai_socktype,
            protocol: entry.ai_protocol,
            address: place[..(room as usize).min(place.len())].to_vec(),
            canonname: if entry.ai_canonname.is_null() {
                None
            } else {
                Some(
                    unsafe { CStr::from_ptr(entry.ai_canonname) }
                        .to_bytes_with_nul()
                        .to_vec(),
                )
            },
        });
        cursor = entry.ai_next;
    }
    unsafe { libc::freeaddrinfo(found) };
    Ok(entries)
}

extern "C" fn ios_gai_strerror(code: i32) -> usize {
    let text: &'static [u8] = match code {
        0 => b"Success\0",
        1 => b"Address family for hostname not supported\0",
        2 => b"Temporary failure in name resolution\0",
        3 => b"Invalid value for ai_flags\0",
        4 => b"Non-recoverable failure in name resolution\0",
        5 => b"ai_family not supported\0",
        6 => b"Memory allocation failure\0",
        7 => b"No address associated with hostname\0",
        8 => b"nodename nor servname provided, or not known\0",
        9 => b"servname not supported for ai_socktype\0",
        10 => b"ai_socktype not supported\0",
        11 => b"System error\0",
        12 => b"Invalid value for hints\0",
        13 => b"Resolved protocol is unknown\0",
        14 => b"Argument buffer overflow\0",
        _ => b"Unknown error\0",
    };
    text.as_ptr() as usize
}

fn parse_service_port(service: *const libc::c_char) -> u16 {
    if service.is_null() {
        return 80;
    }
    let text = unsafe { CStr::from_ptr(service) }.to_string_lossy();
    if let Ok(port) = text.trim().parse::<u16>() {
        return port;
    }
    if text.trim().eq_ignore_ascii_case("https") {
        443
    } else {
        80
    }
}

/// A `struct hostent` (the same layout on both) for one name and address, kept per thread.
/// `family` is Apple's number.
fn host_entry(hostname: &str, family: i32, address: &[u8]) -> usize {
    #[repr(C)]
    struct HostEntry {
        name: *mut libc::c_char,
        aliases: *mut *mut libc::c_char,
        addrtype: i32,
        length: i32,
        addr_list: *mut *mut u8,
        null_alias: *mut libc::c_char,
        addr_pointers: [*mut u8; 2],
        address: [u8; IPV6_ADDRESS_BYTES],
        name_bytes: [u8; 256],
    }
    thread_local! {
        static ENTRY: std::cell::UnsafeCell<HostEntry> = const {
            std::cell::UnsafeCell::new(HostEntry {
                name: std::ptr::null_mut(),
                aliases: std::ptr::null_mut(),
                addrtype: 0,
                length: 0,
                addr_list: std::ptr::null_mut(),
                null_alias: std::ptr::null_mut(),
                addr_pointers: [std::ptr::null_mut(); 2],
                address: [0; IPV6_ADDRESS_BYTES],
                name_bytes: [0; 256],
            })
        };
    }
    ENTRY.with(|cell| unsafe {
        let record = &mut *cell.get();
        let bytes = hostname.as_bytes();
        let copy_length = bytes.len().min(record.name_bytes.len() - 1);
        record.name_bytes[..copy_length].copy_from_slice(&bytes[..copy_length]);
        record.name_bytes[copy_length] = 0;
        record.addrtype = family;
        record.length = address.len() as i32;
        record.address[..address.len()].copy_from_slice(address);
        record.null_alias = std::ptr::null_mut();
        record.addr_pointers[0] = record.address.as_mut_ptr();
        record.addr_pointers[1] = std::ptr::null_mut();
        record.name = record.name_bytes.as_mut_ptr() as *mut libc::c_char;
        record.aliases = &mut record.null_alias;
        record.addr_list = record.addr_pointers.as_mut_ptr();
        (record as *mut HostEntry) as usize
    })
}

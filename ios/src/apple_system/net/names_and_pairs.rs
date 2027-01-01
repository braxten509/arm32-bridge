//! Names of protocols, services and network cards, pairs of sockets, and other small socket calls.
//!
//! Used by `super::register`. Uses `super::lookup`, `crate::apple_system::set_host_errno`,
//! `crate::loader::symbols` and the host's `libc`.
//!
//! Main parts, in order: the protocol table, `register`, protocols, services, and sockets.

use std::cell::Cell;

use libc::c_char;

use super::lookup::{host_entry, ios_gethostbyname};
use crate::apple_system::set_host_errno;
use crate::apple_system::user_accounts::MOBILE_ID;
use crate::loader::symbols::{leak, leak_cstr, Registry};
use crate::loader::varargs::null_terminated_bytes;

/// Protocols by name and number, as in an iPhone's `/etc/protocols`.
const PROTOCOLS: [(&str, i32); 6] = [
    ("ip", 0),
    ("icmp", 1),
    ("tcp", 6),
    ("udp", 17),
    ("ipv6", 41),
    ("ipv6-icmp", 58),
];
/// Services games ask for by name; both kinds of socket use the same port.
const SERVICES: [(&str, u16); 12] = [
    ("ftp", 21),
    ("ssh", 22),
    ("telnet", 23),
    ("smtp", 25),
    ("domain", 53),
    ("http", 80),
    ("pop3", 110),
    ("ntp", 123),
    ("imap", 143),
    ("https", 443),
    ("imaps", 993),
    ("pop3s", 995),
];

/// The host's request that tells whether urgent data comes next.
const AT_URGENT_MARK: i32 = 0x8905;

/// `struct protoent`, alike on both systems.
#[repr(C)]
struct Protocol {
    name: usize,
    other_names: usize,
    number: i32,
}

/// `struct servent`, alike on both systems; the port is in network order.
#[repr(C)]
struct Service {
    name: usize,
    other_names: usize,
    port: i32,
    protocol: usize,
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "getprotobyname": protocol_named, "getprotobynumber": protocol_numbered, "getservbyname": service_named,
        "getservbyport": service_at, "if_nameindex": libc::if_nameindex, "if_freenameindex": libc::if_freenameindex,
        "gethostbyname2": host_named, "gethostent": next_host_entry, "sethostent": reset_host_entries,
        "endhostent": close_host_entries, "inet_network": address_in_own_order, "socketpair": pair,
        "sockatmark": at_mark, "getpeereid": owner_of_peer, "connectx": not_supported, "disconnectx": not_supported,
    );
}

extern "C" fn not_supported() -> i32 {
    set_host_errno(libc::ENOTSUP);
    -1
}

/// A list of other names with nothing in it.
fn no_names() -> usize {
    leak(0usize)
}

// ----- Protocols and services: each answer is made once and kept -----

fn protocol(wanted: impl Fn(&(&str, i32)) -> bool) -> usize {
    static ANSWERS: std::sync::OnceLock<[usize; 6]> = std::sync::OnceLock::new();
    let answers = ANSWERS.get_or_init(|| {
        PROTOCOLS.map(|(name, number)| {
            leak(Protocol {
                name: leak_cstr(name),
                other_names: no_names(),
                number,
            })
        })
    });
    PROTOCOLS.iter().position(wanted).map_or(0, |at| answers[at])
}

unsafe extern "C" fn protocol_named(name: *const c_char) -> usize {
    let name = null_terminated_bytes(name).to_ascii_lowercase();
    protocol(|(known, _)| known.as_bytes() == name)
}

extern "C" fn protocol_numbered(number: i32) -> usize {
    protocol(|(_, known)| *known == number)
}

/// The service for `tcp` (also when no protocol is named) or `udp`.
unsafe fn service(wanted: impl Fn(&(&str, u16)) -> bool, protocol: *const c_char) -> usize {
    static ANSWERS: std::sync::OnceLock<[[usize; 12]; 2]> = std::sync::OnceLock::new();
    let kinds = ["tcp", "udp"];
    let asked = null_terminated_bytes(protocol);
    let kind = if asked.is_empty() {
        0
    } else {
        match kinds.iter().position(|kind| kind.as_bytes() == asked) {
            Some(kind) => kind,
            None => return 0,
        }
    };
    let answers = ANSWERS.get_or_init(|| {
        kinds.map(|kind| {
            SERVICES.map(|(name, port)| {
                leak(Service {
                    name: leak_cstr(name),
                    other_names: no_names(),
                    port: i32::from(port.to_be()),
                    protocol: leak_cstr(kind),
                })
            })
        })
    });
    SERVICES.iter().position(wanted).map_or(0, |at| answers[kind][at])
}

unsafe extern "C" fn service_named(name: *const c_char, protocol: *const c_char) -> usize {
    let name = null_terminated_bytes(name);
    service(|(known, _)| known.as_bytes() == name, protocol)
}

unsafe extern "C" fn service_at(port: i32, protocol: *const c_char) -> usize {
    let port = u16::from_be(port as u16);
    service(|(_, known)| *known == port, protocol)
}

// ----- Addresses and sockets -----

/// `gethostbyname2`: only the older kind of address has this form of answer here.
extern "C" fn host_named(name: *const c_char, family: i32) -> usize {
    if family == libc::AF_INET {
        ios_gethostbyname(name)
    } else {
        0
    }
}

thread_local! {
    static HOST_ENTRY_INDEX: Cell<u8> = const { Cell::new(0) };
}

/// `sethostent`: rewinds the host-table cursor so the next `gethostent` starts from `localhost`.
extern "C" fn reset_host_entries(_stay_open: i32) {
    HOST_ENTRY_INDEX.set(0);
}

/// `endhostent`: closes and resets the host-table cursor.
extern "C" fn close_host_entries() {
    HOST_ENTRY_INDEX.set(0);
}

/// `gethostent`: yields `localhost` (`127.0.0.1`) once per scan, then null at end of table.
extern "C" fn next_host_entry() -> usize {
    let index = HOST_ENTRY_INDEX.get();
    if index > 0 {
        return 0;
    }
    HOST_ENTRY_INDEX.set(1);
    host_entry("localhost", libc::AF_INET, &[127, 0, 0, 1])
}

/// `inet_network`: one to four numbers with points between, one byte each, the last one lowest.
unsafe extern "C" fn address_in_own_order(text: *const c_char) -> u32 {
    let text = String::from_utf8_lossy(null_terminated_bytes(text)).into_owned();
    let part = |part: &str| match part.strip_prefix("0x").or(part.strip_prefix("0X")) {
        Some(digits) => u8::from_str_radix(digits, 16).ok(),
        None if part.len() > 1 && part.starts_with('0') => u8::from_str_radix(part, 8).ok(),
        None => part.parse().ok(),
    };
    let parts: Option<Vec<u8>> = text.trim_end().split('.').map(part).collect();
    match parts {
        Some(parts) if parts.len() <= 4 => parts.iter().fold(0, |all, &part| all << 8 | u32::from(part)),
        _ => u32::MAX,
    }
}

/// `socketpair`: only sockets inside the device pair up; both kinds have Apple's numbers.
unsafe extern "C" fn pair(family: i32, kind: i32, protocol: i32, out: *mut i32) -> i32 {
    if family != libc::AF_UNIX {
        set_host_errno(libc::EAFNOSUPPORT);
        return -1;
    }
    libc::socketpair(family, kind, protocol, out)
}

extern "C" fn at_mark(socket: i32) -> i32 {
    let mut at_mark = 0;
    if unsafe { libc::ioctl(socket, AT_URGENT_MARK as _, &mut at_mark) } < 0 {
        return -1;
    }
    at_mark
}

/// `getpeereid`: whoever a local socket leads to is the same app.
unsafe extern "C" fn owner_of_peer(socket: i32, user: *mut u32, group: *mut u32) -> i32 {
    if libc::fcntl(socket, libc::F_GETFD) < 0 {
        return -1;
    }
    *user = MOBILE_ID;
    *group = MOBILE_ID;
    0
}

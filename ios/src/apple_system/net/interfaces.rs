//! Network interfaces by number and name, and the well-known IPv6 addresses.
//!
//! Used by `super::register`. `apple::services` reports the same link. Uses `crate::apple_system` and `crate::loader::symbols`.
//!
//! The interfaces are the ones an iPhone game is told about, not the host's: `en0` with the
//! number `getifaddrs` gives it, and the loopback `lo0`.
//!
//! Main parts, in order: the tables, `register`, and the two lookups.

use std::ffi::CStr;

use crate::apple_system::set_host_errno;
use crate::loader::symbols::{leak, Registry};

/// The number and name of the one Wi-Fi link a game sees.
pub const INTERFACE_INDEX: u16 = 1;
pub const INTERFACE_NAME: &str = "en0";
/// `IF_NAMESIZE`: the room `if_indextoname`'s buffer has.
const INTERFACE_NAME_BYTES: usize = 16;
const LOOPBACK_NAME: &str = "lo0";
const INTERFACES: [(u32, &str); 2] = [
    (INTERFACE_INDEX as u32, INTERFACE_NAME),
    (INTERFACE_INDEX as u32 + 1, LOOPBACK_NAME),
];

/// Apple's `in6addr_*` variables, each written as its first and last groups.
const IPV6_ADDRESSES: [(&str, u16, u16); 5] = [
    ("in6addr_any", 0, 0),
    ("in6addr_loopback", 0, 1),
    ("in6addr_nodelocal_allnodes", 0xff01, 1),
    ("in6addr_linklocal_allnodes", 0xff02, 1),
    ("in6addr_linklocal_allrouters", 0xff02, 2),
];

/// `struct in6_addr`, which starts on a 4-byte boundary.
#[repr(C, align(4))]
struct Ipv6Address([u8; 16]);

pub(super) fn register(registry: &mut Registry) {
    registry.function("if_nametoindex", ios_if_nametoindex as usize);
    registry.function("if_indextoname", ios_if_indextoname as usize);
    for (name, first, last) in IPV6_ADDRESSES {
        let address = std::net::Ipv6Addr::new(first, 0, 0, 0, 0, 0, 0, last);
        registry.data(name, leak(Ipv6Address(address.octets())));
    }
}

unsafe extern "C" fn ios_if_nametoindex(name: *const libc::c_char) -> u32 {
    let wanted = (!name.is_null()).then(|| CStr::from_ptr(name).to_bytes());
    let found = INTERFACES.iter().find(|(_, name)| Some(name.as_bytes()) == wanted);
    found.map_or_else(
        || {
            set_host_errno(libc::ENXIO);
            0
        },
        |&(index, _)| index,
    )
}

unsafe extern "C" fn ios_if_indextoname(index: u32, out: *mut u8) -> *mut u8 {
    let Some(&(_, name)) = INTERFACES.iter().find(|(number, _)| *number == index) else {
        set_host_errno(libc::ENXIO);
        return std::ptr::null_mut();
    };
    if out.is_null() {
        set_host_errno(libc::EFAULT);
        return std::ptr::null_mut();
    }
    std::ptr::write_bytes(out, 0, INTERFACE_NAME_BYTES);
    std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
    out
}

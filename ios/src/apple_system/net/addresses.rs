//! Socket address translation and offline-device boundary checks for Apple networking.
//!
//! Used by `super::{control, lookup, options, sockets, net_tests}`. Uses `crate::apple_system`
//! for host `errno` access and `libc` for host socket-address structures and family numbers.
//!
//! Main parts, in order: address layout constants, `HostAddress` wrapper, family/errno helpers,
//! Apple-to-host and host-to-Apple socket address conversion, loopback checks, and offline logs.

use std::sync::Mutex;

pub(super) const APPLE_AF_INET6: i32 = 30;
pub(super) const IPV6_ADDRESS_BYTES: usize = 16;

const IPV4_ADDRESS_BYTES: usize = 4;

const SOCKADDR_IN_LENGTH: usize = 16;
const SOCKADDR_IN6_LENGTH: usize = 28;
const UNIX_APPLE_MAX_LENGTH: usize = 106;
const UNIX_HOST_MAX_PATH: usize = 107;
const UNIX_APPLE_MAX_PATH: usize = 103;
const IPV4_LOOPBACK_OCTET: u8 = 127;
const IPV4_LOOPBACK_BYTES: [u8; IPV4_ADDRESS_BYTES] = [127, 0, 0, 1];
const IPV6_LOOPBACK_BYTES: [u8; IPV6_ADDRESS_BYTES] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

pub(super) struct HostAddress {
    storage: libc::sockaddr_storage,
    pub(super) length: u32,
}

impl HostAddress {
    pub(super) fn empty() -> Self {
        HostAddress {
            storage: unsafe { std::mem::zeroed() },
            length: std::mem::size_of::<libc::sockaddr_storage>() as u32,
        }
    }

    pub(super) fn pointer(&self) -> *const libc::sockaddr {
        &self.storage as *const _ as *const libc::sockaddr
    }

    pub(super) fn pointer_mut(&mut self) -> *mut libc::sockaddr {
        &mut self.storage as *mut _ as *mut libc::sockaddr
    }

    pub(super) fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.pointer() as *const u8, self.length as usize) }
    }
}

pub(super) fn set_errno(linux: i32) {
    unsafe { *crate::apple_system::host_errno() = linux };
}

pub(super) fn host_family(apple: i32) -> i32 {
    if apple == APPLE_AF_INET6 {
        libc::AF_INET6
    } else {
        apple
    }
}

pub(super) fn apple_family(host: i32) -> i32 {
    if host == libc::AF_INET6 {
        APPLE_AF_INET6
    } else {
        host
    }
}

/// Converts an Apple socket address into the host layout, setting host `errno` on failure.
pub(super) unsafe fn host_address(apple: *const u8, length: u32) -> Option<HostAddress> {
    let mut output = HostAddress::empty();
    let place = output.pointer_mut() as *mut u8;
    let length = length as usize;
    if apple.is_null() || length < 2 {
        set_errno(libc::EINVAL);
        return None;
    }
    let family = *apple.add(1) as i32;
    let (needed, host) = match family {
        libc::AF_INET => (SOCKADDR_IN_LENGTH, libc::AF_INET),
        APPLE_AF_INET6 => (SOCKADDR_IN6_LENGTH, libc::AF_INET6),
        libc::AF_UNIX => {
            let path = std::slice::from_raw_parts(apple.add(2), length.min(UNIX_APPLE_MAX_LENGTH) - 2);
            let path = &path[..path.iter().position(|&byte| byte == 0).unwrap_or(path.len())];
            std::ptr::copy_nonoverlapping(path.as_ptr(), place.add(2), path.len().min(UNIX_HOST_MAX_PATH));
            *(place as *mut u16) = libc::AF_UNIX as u16;
            output.length = 2 + path.len() as u32 + 1;
            return Some(output);
        }
        libc::AF_UNSPEC => (length.min(SOCKADDR_IN_LENGTH), libc::AF_UNSPEC),
        _ => {
            set_errno(libc::EAFNOSUPPORT);
            return None;
        }
    };
    if length < needed {
        set_errno(libc::EINVAL);
        return None;
    }
    std::ptr::copy_nonoverlapping(apple, place, needed);
    *(place as *mut u16) = host as u16;
    output.length = needed as u32;
    Some(output)
}

/// Reports whether `host` stays on this device: loopback, local Unix socket, or `AF_UNSPEC`.
pub(super) fn on_this_device(host: &HostAddress) -> bool {
    let bytes = host.bytes();
    let family = u16::from_ne_bytes([bytes[0], bytes[1]]) as i32;
    match family {
        libc::AF_INET => bytes.len() >= 8 && bytes[4] == IPV4_LOOPBACK_OCTET,
        libc::AF_INET6 if bytes.len() >= 24 => {
            let address = &bytes[8..24];
            let loopback = address[..15].iter().all(|&byte| byte == 0) && address[15] == 1;
            let mapped = address[..10].iter().all(|&byte| byte == 0)
                && address[10] == 0xFF
                && address[11] == 0xFF
                && address[12] == IPV4_LOOPBACK_OCTET;
            loopback || mapped
        }
        libc::AF_UNIX | libc::AF_UNSPEC => true,
        _ => false,
    }
}

/// Sets `ENETUNREACH` for an off-device destination and logs the refusal once per call name.
pub(super) fn unreachable_error(what: &'static str) {
    log_once(
        what,
        "to an address off this device: answered 'network unreachable' (offline)",
    );
    set_errno(libc::ENETUNREACH);
}

pub(super) fn log_once(what: &'static str, message: &str) {
    static SAID: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !said.contains(&what) {
        said.push(what);
        crate::log!("{what} {message}");
    }
}

/// Writes `host` in Apple's socket-address format, truncating to `*room` while reporting full size.
pub(super) unsafe fn write_apple_address(host: &HostAddress, output: *mut u8, room: *mut u32) {
    if output.is_null() || room.is_null() {
        return;
    }
    let bytes = host.bytes();
    let family = if bytes.len() >= 2 {
        u16::from_ne_bytes([bytes[0], bytes[1]]) as i32
    } else {
        libc::AF_UNSPEC
    };
    let mut apple = match family {
        libc::AF_INET => bytes[..SOCKADDR_IN_LENGTH.min(bytes.len())].to_vec(),
        libc::AF_INET6 => bytes[..SOCKADDR_IN6_LENGTH.min(bytes.len())].to_vec(),
        libc::AF_UNIX => {
            let path = &bytes[2..];
            let path = &path[..path
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(path.len())
                .min(UNIX_APPLE_MAX_PATH)];
            let mut apple = vec![0u8, 0];
            apple.extend_from_slice(path);
            apple.push(0);
            apple
        }
        _ => bytes.to_vec(),
    };
    if apple.len() >= 2 {
        apple[0] = apple.len() as u8;
        apple[1] = apple_family(family) as u8;
    }
    let count = apple.len().min(*room as usize);
    std::ptr::copy_nonoverlapping(apple.as_ptr(), output, count);
    *room = apple.len() as u32;
}

/// Returns the mutable IP address bytes (IPv4 at `4..8`, IPv6 at `8..24`) of an IP socket address.
pub(super) fn ip_part(host: &mut HostAddress) -> Option<&mut [u8]> {
    let length = host.length as usize;
    let family = i32::from(u16::from_ne_bytes([host.bytes()[0], host.bytes()[1]]));
    let bytes = unsafe { std::slice::from_raw_parts_mut(host.pointer_mut() as *mut u8, length) };
    match family {
        libc::AF_INET if length >= 8 => Some(&mut bytes[4..8]),
        libc::AF_INET6 if length >= 24 => Some(&mut bytes[8..24]),
        _ => None,
    }
}

pub(super) fn loopback_number(address_length: usize) -> &'static [u8] {
    if address_length == IPV4_ADDRESS_BYTES {
        &IPV4_LOOPBACK_BYTES
    } else {
        &IPV6_LOOPBACK_BYTES
    }
}

/// Reports whether `host` is exactly `127.0.0.1` or `::1`, the addresses named by `"localhost"`.
pub(super) fn is_localhost_address(host: &HostAddress) -> bool {
    let mut copy = HostAddress {
        storage: host.storage,
        length: host.length,
    };
    ip_part(&mut copy).is_some_and(|part| part == loopback_number(part.len()))
}

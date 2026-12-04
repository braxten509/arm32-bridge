//! Unit tests for Apple socket address translation, socket options, and offline lookups.
//!
//! Compiled under `#[cfg(test)]` by `super::mod`. Uses `super::{addresses, lookup, options,
//! sockets}` and `crate::apple_system::io::error_location` to verify Apple-side error codes.
//!
//! Main parts, in order: test constants and unit tests covering IPv6 round-tripping through a
//! real socket, offline flight-mode behavior (including dual-stack loopback), and numeric lookup.

use super::addresses::APPLE_AF_INET6;
use super::lookup::ios_freeaddrinfo;
use super::options::APPLE_SOL_SOCKET;
use super::*;
use std::time::{Duration, Instant};

const APPLE_ENETUNREACH: i32 = 51;
const APPLE_EAI_NONAME: i32 = 8;
const APPLE_SO_REUSEADDR: i32 = 0x4;
const APPLE_SO_TYPE: i32 = 0x1008;
const APPLE_AI_NUMERICHOST: i32 = 0x4;

/// An Apple IPv6 loopback address round-trips through a real socket with Apple length and family.
#[test]
fn apple_addresses_round_trip_through_socket() {
    let mut apple = [0u8; 28];
    apple[0] = 28;
    apple[1] = APPLE_AF_INET6 as u8;
    apple[23] = 1; // ::1
    let descriptor = ios_socket(APPLE_AF_INET6, libc::SOCK_DGRAM, 0);
    assert!(descriptor >= 0, "no IPv6 socket");
    assert_eq!(ios_bind(descriptor, apple.as_ptr(), 28), 0, "bind to [::1]:0 failed");
    let mut returned = [0u8; 64];
    let mut length = 64u32;
    assert_eq!(ios_getsockname(descriptor, returned.as_mut_ptr(), &mut length), 0);
    assert_eq!(length, 28);
    assert_eq!(returned[0], 28, "Apple length byte");
    assert_eq!(returned[1], APPLE_AF_INET6 as u8, "Apple family number");
    assert_ne!(u16::from_be_bytes([returned[2], returned[3]]), 0, "no port given");
    assert_eq!(&returned[8..24], &apple[8..24], "address changed");
    let reuse = 1i32;
    assert_eq!(
        ios_setsockopt(
            descriptor,
            APPLE_SOL_SOCKET,
            APPLE_SO_REUSEADDR,
            &reuse as *const i32 as *const u8,
            4
        ),
        0
    );
    let mut value = 0i32;
    let mut size = 4u32;
    assert_eq!(
        ios_getsockopt(
            descriptor,
            APPLE_SOL_SOCKET,
            APPLE_SO_TYPE,
            &mut value as *mut i32 as *mut u8,
            &mut size
        ),
        0
    );
    assert_eq!(value, libc::SOCK_DGRAM, "SO_TYPE read through Apple's number");
    unsafe { libc::close(descriptor) };
}

/// Offline mode refuses remote hosts and names without waiting while keeping loopback working.
#[test]
fn the_network_is_offline_without_waiting() {
    let started = Instant::now();
    let descriptor = ios_socket(libc::AF_INET, libc::SOCK_STREAM, 0);
    let mut remote = [0u8; 16];
    remote[..8].copy_from_slice(&[16, 2, 0, 80, 192, 0, 2, 1]); // 192.0.2.1:80 (documentation address)
    assert_eq!(
        ios_connect(descriptor, remote.as_ptr(), 16),
        -1,
        "connected to another machine"
    );
    assert_eq!(
        unsafe { *crate::apple_system::io::error_location() },
        APPLE_ENETUNREACH,
        "not Apple's ENETUNREACH"
    );
    unsafe { libc::close(descriptor) };
    let mut list = std::ptr::null_mut();
    assert_eq!(
        ios_getaddrinfo(c"example.com".as_ptr(), c"80".as_ptr(), std::ptr::null(), &mut list),
        APPLE_EAI_NONAME
    );
    assert_eq!(ios_gethostbyname(c"example.com".as_ptr()), 0);
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "offline answers took {:?}",
        started.elapsed()
    );
    assert_eq!(
        ios_getaddrinfo(c"localhost".as_ptr(), c"80".as_ptr(), std::ptr::null(), &mut list),
        0,
        "localhost not found"
    );
    ios_freeaddrinfo(list);

    // A listener bound to "any address" binds only loopback and still accepts loopback clients.
    let server = ios_socket(libc::AF_INET, libc::SOCK_STREAM, 0);
    let mut local = [0u8; 16];
    local[..8].copy_from_slice(&[16, 2, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ios_bind(server, local.as_ptr(), 16), 0);
    assert_eq!(ios_listen(server, 1), 0);
    let mut length = 16u32;
    assert_eq!(ios_getsockname(server, local.as_mut_ptr(), &mut length), 0);
    assert_eq!(
        &local[4..8],
        &[127, 0, 0, 1],
        "a wildcard bind is reachable from other machines"
    );
    let client = ios_socket(libc::AF_INET, libc::SOCK_STREAM, 0);
    assert_eq!(ios_connect(client, local.as_ptr(), 16), 0, "loopback refused");
    unsafe {
        libc::close(client);
        libc::close(server);
    }

    // A dual-stack IPv6 server on "any address" still accepts a 127.0.0.1 client.
    let server = ios_socket(APPLE_AF_INET6, libc::SOCK_STREAM, 0);
    let mut wildcard_ipv6 = [0u8; 28];
    wildcard_ipv6[0] = 28;
    wildcard_ipv6[1] = APPLE_AF_INET6 as u8;
    assert_eq!(ios_bind(server, wildcard_ipv6.as_ptr(), 28), 0);
    assert_eq!(ios_listen(server, 1), 0);
    let mut length = 28u32;
    assert_eq!(ios_getsockname(server, wildcard_ipv6.as_mut_ptr(), &mut length), 0);
    let ipv4_address = [
        16u8,
        2,
        wildcard_ipv6[2],
        wildcard_ipv6[3],
        127,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    let client = ios_socket(libc::AF_INET, libc::SOCK_STREAM, 0);
    assert_eq!(
        ios_connect(client, ipv4_address.as_ptr(), 16),
        0,
        "dual-stack server refused 127.0.0.1"
    );
    let mut peer_length = 28u32;
    let accepted = ios_accept(server, wildcard_ipv6.as_mut_ptr(), &mut peer_length);
    assert!(accepted >= 0, "the 127.0.0.1 client wasn't accepted");
    unsafe {
        libc::close(accepted);
        libc::close(client);
        libc::close(server);
    }
}

#[test]
fn numeric_lookups_come_back_in_apple_layout() {
    let hints = AppleAddrinfo {
        flags: APPLE_AI_NUMERICHOST,
        family: libc::AF_INET,
        socktype: libc::SOCK_STREAM,
        protocol: 0,
        addrlen: 0,
        canonname: std::ptr::null_mut(),
        addr: std::ptr::null_mut(),
        next: std::ptr::null_mut(),
    };
    let mut list = std::ptr::null_mut();
    assert_eq!(
        ios_getaddrinfo(c"127.0.0.1".as_ptr(), c"80".as_ptr(), &hints, &mut list),
        0
    );
    let entry = unsafe { &*list };
    assert_eq!(entry.family, libc::AF_INET);
    assert_eq!(entry.addrlen, 16);
    let address = unsafe { std::slice::from_raw_parts(entry.addr, 16) };
    assert_eq!(&address[..8], &[16, 2, 0, 80, 127, 0, 0, 1]);
    ios_freeaddrinfo(list);
    assert_eq!(
        ios_getaddrinfo(c"not an address".as_ptr(), std::ptr::null(), &hints, &mut list),
        APPLE_EAI_NONAME,
        "EAI_NONAME in Apple's number"
    );
}

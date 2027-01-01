//! Apple sockets, socket options, polling, and offline-first name lookups.
//!
//! Used by `crate::apple_system::register`, `crate::iphone_32bit::net`, and `net_tests`. Translates
//! Apple's socket address layout, IPv6 family number, option/flag/poll bits, and lookup errors
//! to and from Linux/Android while keeping all non-loopback network traffic offline.
//!
//! Main parts, in order: job submodules (`addresses`, `control`, `interfaces`, `lookup`,
//! `lookup_errors`, `messages`, `options`, `resolver`, `send_file`, `sockets`), crate-internal re-exports for the 32-bit bridge, companion tests, and `register`.

mod addresses;
pub mod control;
pub mod interfaces;
pub mod lookup;
pub mod lookup_errors;
mod messages;
mod names_and_pairs;
pub mod options;
mod resolver;
mod send_file;
pub mod sockets;

#[cfg(feature = "own_tests")]
mod net_tests;

use crate::loader::symbols::Registry;

pub use control::{ios_ioctl_handler, ios_select};
pub use interfaces::{INTERFACE_INDEX, INTERFACE_NAME};
pub use lookup::{
    apple_lookup_error, find_addresses, ios_gethostbyname, ios_getnameinfo, ios_inet_ntop, ios_inet_pton, AddressEntry,
    Hints,
};
#[cfg(feature = "own_tests")]
pub(crate) use lookup::{ios_getaddrinfo, AppleAddrinfo};
pub use lookup_errors::last_lookup_error;
pub use messages::{ios_recvmsg, ios_sendmsg, AppleMessage, MOST_PIECES};
pub use options::{ios_getsockopt, ios_setsockopt};
pub use sockets::{
    ios_accept, ios_bind, ios_connect, ios_getpeername, ios_getsockname, ios_listen, ios_recv, ios_recvfrom, ios_send,
    ios_sendto, ios_socket,
};

/// Registers all Apple networking, polling, and name-lookup stand-in functions.
pub fn register(registry: &mut Registry) {
    sockets::register(registry);
    options::register(registry);
    control::register(registry);
    lookup::register(registry);
    lookup_errors::register(registry);
    interfaces::register(registry);
    messages::register(registry);
    resolver::register(registry);
    names_and_pairs::register(registry);
    send_file::register(registry);
}

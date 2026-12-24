//! `res_9_ninit` and `res_9_ndestroy`: starting and ending Apple's DNS resolver state.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and host `libc`.
//!
//! The state is filled as on an iPhone with no network: the usual settings and no name server.
//!
//! Main parts, in order: resolver flags, the `AppleResolver` layout, `register`, and the two
//! entry points.

use crate::loader::symbols::Registry;

const APPLE_RESOLVER_STARTED: u64 = 0x1;
const APPLE_RESOLVER_RECURSE: u64 = 0x40;
const APPLE_RESOLVER_DEFAULT_NAMES: u64 = 0x80;
const APPLE_RESOLVER_SEARCH_DOMAINS: u64 = 0x200;
const RETRANSMIT_SECONDS: i32 = 5;
const TRIES: i32 = 2;
/// A name with this many dots is tried as it is first.
const DOTS_BEFORE_ABSOLUTE: u8 = 1;
const NO_SOCKET: i32 = -1;
/// Flags saying the resolver's own connection is open.
const CONNECTION_FLAGS: u32 = 0x1 | 0x2;
/// Which of the trailing words holds the pointer to the IPv6 extension.
const EXTENSION_WORD: usize = 3;
/// `sizeof(struct __res_9_state)` on arm64.
const APPLE_RESOLVER_BYTES: usize = 552;

/// Apple's `struct __res_9_state`.
#[repr(C)]
struct AppleResolver {
    retransmit_seconds: i32,
    tries: i32,
    options: u64,
    server_count: i32,
    servers: [[u32; 4]; 3],
    query_number: u16,
    search_list: [usize; 7],
    default_domain: [u8; 256],
    print_flags: u64,
    /// Two 4-bit fields: `ndots` (low) and `nsort`.
    dots_and_sort: u8,
    unused: [u8; 3],
    sort_list: [[u32; 2]; 10],
    query_hook: usize,
    reply_hook: usize,
    host_error: i32,
    stream_socket: i32,
    flags: u32,
    padding: u32,
    extension: [u64; 5],
}

const _: () = assert!(std::mem::size_of::<AppleResolver>() == APPLE_RESOLVER_BYTES);

pub(super) fn register(registry: &mut Registry) {
    registry.function("res_9_ninit", start_resolver as usize);
    registry.function("res_9_ndestroy", end_resolver as usize);
}

unsafe extern "C" fn start_resolver(state: *mut AppleResolver) -> i32 {
    if state.is_null() {
        return -1;
    }
    std::ptr::write_bytes(state, 0, 1);
    let state = &mut *state;
    state.retransmit_seconds = RETRANSMIT_SECONDS;
    state.tries = TRIES;
    state.options =
        APPLE_RESOLVER_STARTED | APPLE_RESOLVER_RECURSE | APPLE_RESOLVER_DEFAULT_NAMES | APPLE_RESOLVER_SEARCH_DOMAINS;
    state.dots_and_sort = DOTS_BEFORE_ABSOLUTE;
    state.stream_socket = NO_SOCKET;
    libc::getrandom((&mut state.query_number as *mut u16).cast(), 2, 0);
    0
}

/// No connection or extension is ever made here, so only the marks are cleared. (A state never
/// started holds zeroes: its "socket 0" must not be closed.)
unsafe extern "C" fn end_resolver(state: *mut AppleResolver) {
    let Some(state) = state.as_mut() else { return };
    state.options &= !APPLE_RESOLVER_STARTED;
    state.flags &= !CONNECTION_FLAGS;
    state.stream_socket = NO_SOCKET;
    state.extension[EXTENSION_WORD] = 0;
}

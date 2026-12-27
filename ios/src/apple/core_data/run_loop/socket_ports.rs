//! Foundation `NSMessagePort`, `NSSocketPort`, `NSPort` connection hooks, and `NSRunLoop` server mode.
//!
//! Used by `super::register` alongside `super::port`. Implements in-process local message ports
//! (`NSMessagePort`) and real TCP/UDP/Unix socket ports (`NSSocketPort`) backed by POSIX sockets.
//!
//! Uses `crate::apple::core_data::{data, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: socket and port constants, state storage, `register`, `NSMessagePort`
//! methods, `NSSocketPort` methods, and `NSPort` / `NSRunLoop` additions.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, ToSocketAddrs};
use std::sync::Mutex;

use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const INVALID_KEY: &str = "portInvalid";
const MESSAGE_VALID_KEY: &str = "messagePortValid";
const DEFAULT_PROTOCOL_FAMILY: i32 = libc::AF_INET;
const DEFAULT_SOCKET_TYPE: i32 = libc::SOCK_STREAM;
const DEFAULT_PROTOCOL: i32 = libc::IPPROTO_TCP;

struct SocketState {
    descriptor: i32,
    family: i32,
    socket_type: i32,
    protocol: i32,
    address: Vec<u8>,
    valid: bool,
}

impl Drop for SocketState {
    fn drop(&mut self) {
        if self.descriptor >= 0 {
            unsafe { libc::close(self.descriptor) };
            self.descriptor = -1;
        }
    }
}

static SOCKET_PORTS: Mutex<Option<HashMap<Id, SocketState>>> = Mutex::new(None);

/// Registers `NSMessagePort`, `NSSocketPort`, `NSPort` connection helpers, and `NSRunLoop` server mode.
pub(super) fn register() {
    let port = runtime::class_named("NSPort");
    if port != 0 {
        methods(
            port,
            &[
                ("addConnection:toRunLoop:forMode:", port_add_connection as usize),
                ("removeConnection:fromRunLoop:forMode:", port_remove_connection as usize),
            ],
        );
    }

    let message_port = define_class("NSMessagePort", "NSPort", INSTANCE_SIZE);
    methods(
        message_port,
        &[
            ("init", message_port_init as usize),
            ("invalidate", message_port_invalidate as usize),
            ("isValid", message_port_is_valid as usize),
        ],
    );

    let socket_port = define_class("NSSocketPort", "NSPort", INSTANCE_SIZE);
    methods(
        socket_port,
        &[
            ("init", socket_port_init as usize),
            ("initWithTCPPort:", socket_port_init_tcp as usize),
            (
                "initWithProtocolFamily:socketType:protocol:address:",
                socket_port_init_address as usize,
            ),
            (
                "initWithProtocolFamily:socketType:protocol:socket:",
                socket_port_init_native as usize,
            ),
            ("initRemoteWithTCPPort:host:", socket_port_init_remote_tcp as usize),
            (
                "initRemoteWithProtocolFamily:socketType:protocol:address:",
                socket_port_init_remote_address as usize,
            ),
            ("protocolFamily", socket_port_family as usize),
            ("socketType", socket_port_type as usize),
            ("protocol", socket_port_protocol as usize),
            ("address", socket_port_address as usize),
            ("socket", socket_port_descriptor as usize),
            ("invalidate", socket_port_invalidate as usize),
            ("isValid", socket_port_is_valid as usize),
        ],
    );

    let run_loop = runtime::class_named("NSRunLoop");
    if run_loop != 0 {
        methods(run_loop, &[("configureAsServer", run_loop_configure_server as usize)]);
    }
}

fn socket_table() -> std::sync::MutexGuard<'static, Option<HashMap<Id, SocketState>>> {
    SOCKET_PORTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn clean_up_socket(object: Id) {
    let removed = socket_table().as_mut().and_then(|table| table.remove(&object));
    drop(removed);
    runtime::object_finished(object);
}

fn sockaddr_ipv4_bytes(address: Ipv4Addr, port: u16) -> Vec<u8> {
    let mut raw: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    raw.sin_family = libc::AF_INET as libc::sa_family_t;
    raw.sin_port = port.to_be();
    raw.sin_addr = libc::in_addr {
        s_addr: u32::from_ne_bytes(address.octets()),
    };
    let slice = unsafe {
        std::slice::from_raw_parts(
            (&raw as *const libc::sockaddr_in) as *const u8,
            std::mem::size_of::<libc::sockaddr_in>(),
        )
    };
    slice.to_vec()
}

fn socket_local_address(descriptor: i32) -> Vec<u8> {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    if unsafe { libc::getsockname(descriptor, (&mut storage as *mut _) as *mut libc::sockaddr, &mut length) } == 0 {
        let count = (length as usize).min(std::mem::size_of::<libc::sockaddr_storage>());
        return unsafe { std::slice::from_raw_parts((&storage as *const _) as *const u8, count).to_vec() };
    }
    Vec::new()
}

fn store_socket_state(object: Id, state: SocketState) -> Id {
    counted::track(object, clean_up_socket);
    socket_table().get_or_insert_with(HashMap::new).insert(object, state);
    object
}

// ----- NSMessagePort -----

extern "C" fn message_port_init(this: Id, _: Sel) -> Id {
    property_set(this, INVALID_KEY, 0);
    property_set(this, MESSAGE_VALID_KEY, 1);
    this
}

extern "C" fn message_port_invalidate(this: Id, _: Sel) {
    if property_get(this, INVALID_KEY).unwrap_or(0) != 0 {
        return;
    }
    property_set(this, INVALID_KEY, 1);
    property_set(this, MESSAGE_VALID_KEY, 0);
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    let name = string::hand_out("NSPortDidBecomeInvalidNotification");
    runtime::send(center, "postNotificationName:object:", &[name, this]);
}

extern "C" fn message_port_is_valid(this: Id, _: Sel) -> bool {
    property_get(this, INVALID_KEY).unwrap_or(0) == 0
}

// ----- NSSocketPort -----

extern "C" fn socket_port_init(this: Id, _: Sel) -> Id {
    socket_port_init_tcp(this, 0, 0)
}

extern "C" fn socket_port_init_tcp(this: Id, _: Sel, port: u16) -> Id {
    let address_bytes = sockaddr_ipv4_bytes(Ipv4Addr::UNSPECIFIED, port);
    let address_data = counted::autorelease(data::make(&address_bytes));
    socket_port_init_address(
        this,
        0,
        DEFAULT_PROTOCOL_FAMILY,
        DEFAULT_SOCKET_TYPE,
        DEFAULT_PROTOCOL,
        address_data,
    )
}

extern "C" fn socket_port_init_address(
    this: Id,
    _: Sel,
    family: i32,
    socket_type: i32,
    protocol: i32,
    address_data: Id,
) -> Id {
    let descriptor = unsafe { libc::socket(family, socket_type, protocol) };
    if descriptor < 0 {
        return 0;
    }
    let reuse: i32 = 1;
    unsafe {
        libc::setsockopt(
            descriptor,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            (&reuse as *const i32) as *const libc::c_void,
            std::mem::size_of::<i32>() as libc::socklen_t,
        );
    }
    let mut address = if address_data != 0 {
        data::bytes(address_data)
    } else {
        sockaddr_ipv4_bytes(Ipv4Addr::UNSPECIFIED, 0)
    };
    if !address.is_empty() {
        let bound = unsafe {
            libc::bind(
                descriptor,
                address.as_ptr() as *const libc::sockaddr,
                address.len() as libc::socklen_t,
            )
        };
        if bound != 0 {
            unsafe { libc::close(descriptor) };
            return 0;
        }
        if socket_type == libc::SOCK_STREAM {
            let _ = unsafe { libc::listen(descriptor, 16) };
        }
        let local = socket_local_address(descriptor);
        if !local.is_empty() {
            address = local;
        }
    }
    store_socket_state(
        this,
        SocketState {
            descriptor,
            family,
            socket_type,
            protocol,
            address,
            valid: true,
        },
    )
}

extern "C" fn socket_port_init_native(
    this: Id,
    _: Sel,
    family: i32,
    socket_type: i32,
    protocol: i32,
    descriptor: i32,
) -> Id {
    let address = if descriptor >= 0 {
        socket_local_address(descriptor)
    } else {
        Vec::new()
    };
    store_socket_state(
        this,
        SocketState {
            descriptor,
            family,
            socket_type,
            protocol,
            address,
            valid: descriptor >= 0,
        },
    )
}

extern "C" fn socket_port_init_remote_tcp(this: Id, _: Sel, port: u16, host: Id) -> Id {
    let host_name = if host == 0 {
        "127.0.0.1".to_string()
    } else {
        string::get(host)
    };
    let resolved = (host_name.as_str(), port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut list| {
            list.find_map(|item| match item {
                std::net::SocketAddr::V4(ipv4) => Some(ipv4),
                std::net::SocketAddr::V6(_) => None,
            })
        })
        .unwrap_or_else(|| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    let bytes = sockaddr_ipv4_bytes(*resolved.ip(), resolved.port());
    let address_data = counted::autorelease(data::make(&bytes));
    socket_port_init_remote_address(
        this,
        0,
        DEFAULT_PROTOCOL_FAMILY,
        DEFAULT_SOCKET_TYPE,
        DEFAULT_PROTOCOL,
        address_data,
    )
}

extern "C" fn socket_port_init_remote_address(
    this: Id,
    _: Sel,
    family: i32,
    socket_type: i32,
    protocol: i32,
    address_data: Id,
) -> Id {
    let address = if address_data != 0 {
        data::bytes(address_data)
    } else {
        Vec::new()
    };
    store_socket_state(
        this,
        SocketState {
            descriptor: -1,
            family,
            socket_type,
            protocol,
            address,
            valid: true,
        },
    )
}

extern "C" fn socket_port_family(this: Id, _: Sel) -> i32 {
    socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(DEFAULT_PROTOCOL_FAMILY, |state| state.family)
}

extern "C" fn socket_port_type(this: Id, _: Sel) -> i32 {
    socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(DEFAULT_SOCKET_TYPE, |state| state.socket_type)
}

extern "C" fn socket_port_protocol(this: Id, _: Sel) -> i32 {
    socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(DEFAULT_PROTOCOL, |state| state.protocol)
}

extern "C" fn socket_port_address(this: Id, _: Sel) -> Id {
    let bytes = socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| state.address.clone());
    match bytes {
        Some(bytes) if !bytes.is_empty() => counted::autorelease(data::make(&bytes)),
        _ => 0,
    }
}

extern "C" fn socket_port_descriptor(this: Id, _: Sel) -> i32 {
    socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(-1, |state| state.descriptor)
}

extern "C" fn socket_port_invalidate(this: Id, _: Sel) {
    let became_invalid = {
        let mut table = socket_table();
        if let Some(state) = table.as_mut().and_then(|map| map.get_mut(&this)) {
            let was_valid = state.valid;
            state.valid = false;
            if state.descriptor >= 0 {
                unsafe { libc::close(state.descriptor) };
                state.descriptor = -1;
            }
            was_valid
        } else {
            false
        }
    };
    if became_invalid {
        property_set(this, INVALID_KEY, 1);
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let name = string::hand_out("NSPortDidBecomeInvalidNotification");
        runtime::send(center, "postNotificationName:object:", &[name, this]);
    }
}

extern "C" fn socket_port_is_valid(this: Id, _: Sel) -> bool {
    socket_table()
        .as_ref()
        .and_then(|table| table.get(&this))
        .is_some_and(|state| state.valid)
}

// ----- NSPort & NSRunLoop -----

extern "C" fn port_add_connection(this: Id, _: Sel, _connection: Id, run_loop: Id, mode: Id) {
    if run_loop != 0 {
        runtime::send(run_loop, "addPort:forMode:", &[this, mode]);
    }
}

extern "C" fn port_remove_connection(this: Id, _: Sel, _connection: Id, run_loop: Id, mode: Id) {
    if run_loop != 0 {
        runtime::send(run_loop, "removePort:forMode:", &[this, mode]);
    }
}

extern "C" fn run_loop_configure_server(_this: Id, _: Sel) {}

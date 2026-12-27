//! `CFWriteStream` and `CFSocketStream` pair creation and security-level properties.
//!
//! Used by `super::register` and `super::ftp_stream` to expose `CFWriteStream*`,
//! `CFStreamCreatePairWithSocketTo*`, and `CFSocketStreamPairSetSecurityProtocol`.
//!
//! Uses `super::{cfnetwork, stream_methods}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `WriteStreamState` and lifecycle, `register`, sibling write-stream
//! helpers, `CFSocketStream` pair constructors, and core `CFWriteStream*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::cfnetwork::{
    create_empty_read_stream, release_if_nonzero, retain_if_nonzero, store_read_property, StreamKind,
    NETWORK_UNREACHABLE, STREAM_STATUS_CLOSED, STREAM_STATUS_ERROR, STREAM_STATUS_NOT_OPEN, STREAM_STATUS_OPEN,
};
use super::network_host;
use super::socket_pair_tls::{self, SocketPairTarget};
use super::stream_methods;
use crate::apple::core_data::core_foundation::stream_clients::{self, EVENT_CAN_ACCEPT, EVENT_OPEN_COMPLETED};
use crate::apple::core_data::core_foundation::write_streams as streams;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

const SECURITY_PROTOCOL_NONE: i32 = 0;
const SECURITY_PROTOCOL_SSLV2: i32 = 1;
const SECURITY_PROTOCOL_SSLV3: i32 = 2;
const SECURITY_PROTOCOL_NEGOTIATED_SSL: i32 = 3;

struct WriteStreamState {
    kind: StreamKind,
    opened: bool,
    closed: bool,
    failed: bool,
    written: Vec<u8>,
    properties: HashMap<String, Id>,
}

static WRITE_STREAM_CLASS: OnceLock<Class> = OnceLock::new();
static WRITE_STREAM_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn write_streams() -> &'static Mutex<HashMap<Id, WriteStreamState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, WriteStreamState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFWriteStream` class, `CFSocketStream` functions, and core `CFWriteStream*` calls.
pub(super) fn register(registry: &mut Registry) {
    let write_class = object::define_class("CFWriteStream", "NSObject", INSTANCE_SIZE);
    let write_type_id = type_ids::bind_counted_class(write_class);
    WRITE_STREAM_CLASS.set(write_class).ok();
    WRITE_STREAM_TYPE_ID.set(write_type_id).ok();

    registry.function("CFStreamCreatePairWithSocketToHost", cf_stream_pair_to_host as usize);
    registry.function(
        "CFStreamCreatePairWithSocketToCFHost",
        cf_stream_pair_to_cf_host as usize,
    );
    registry.function(
        "CFStreamCreatePairWithSocketToNetService",
        cf_stream_pair_to_net_service as usize,
    );
    registry.function("CFStreamCreatePairWithSocket", cf_stream_pair_with_socket as usize);
    registry.function(
        "CFSocketStreamPairSetSecurityProtocol",
        cf_socket_stream_pair_set_security_protocol as usize,
    );

    stream_methods::register_writer(write_class);
    registry.function("CFWriteStreamGetTypeID", cf_write_stream_get_type_id as usize);
    registry.function("CFWriteStreamOpen", cf_write_stream_open as usize);
    registry.function("CFWriteStreamWrite", cf_write_stream_write as usize);
    registry.function("CFWriteStreamClose", cf_write_stream_close as usize);
    registry.function("CFWriteStreamCanAcceptBytes", cf_write_stream_can_accept as usize);
    registry.function("CFWriteStreamGetStatus", cf_write_stream_status as usize);
    registry.function("CFWriteStreamCopyProperty", cf_write_stream_copy_property as usize);
    registry.function("CFWriteStreamSetProperty", cf_write_stream_set_property as usize);
}

pub(super) fn create_empty_write_stream(kind: StreamKind) -> Id {
    let Some(&class) = WRITE_STREAM_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    write_streams()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(
            object_id,
            WriteStreamState {
                kind,
                opened: false,
                closed: false,
                failed: false,
                written: Vec::new(),
                properties: HashMap::new(),
            },
        );
    counted::track(object_id, clean_up_write_stream);
    object_id
}

fn clean_up_write_stream(object_id: Id) {
    let removed = write_streams()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    socket_pair_tls::forget_stream(object_id);
    stream_clients::forget(object_id);
    if let Some(state) = removed {
        for (_, property_value) in state.properties {
            release_if_nonzero(property_value);
        }
    }
    runtime::object_finished(object_id);
}

pub(super) fn store_write_property(stream: Id, key: String, value: Id) -> bool {
    retain_if_nonzero(value);
    let previous = {
        let mut table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&stream) else {
            drop(table);
            release_if_nonzero(value);
            return false;
        };
        if value == 0 {
            state.properties.remove(&key)
        } else {
            state.properties.insert(key, value)
        }
    };
    if let Some(old_value) = previous {
        release_if_nonzero(old_value);
    }
    true
}

fn create_socket_pair(
    read_stream_out: *mut Id,
    write_stream_out: *mut Id,
    remote_key: Option<&str>,
    remote_object: Id,
    target: SocketPairTarget,
) {
    let read_id = if !read_stream_out.is_null() {
        let stream = create_empty_read_stream(StreamKind::Socket, 0, 0);
        if let Some(key) = remote_key {
            if remote_object != 0 {
                store_read_property(stream, key.to_string(), remote_object);
            }
        }
        stream
    } else {
        0
    };
    let write_id = if !write_stream_out.is_null() {
        let stream = create_empty_write_stream(StreamKind::Socket);
        if let Some(key) = remote_key {
            if remote_object != 0 {
                store_write_property(stream, key.to_string(), remote_object);
            }
        }
        stream
    } else {
        0
    };
    socket_pair_tls::attach_pair(read_id, write_id, target);
    unsafe {
        if !read_stream_out.is_null() {
            *read_stream_out = read_id;
        }
        if !write_stream_out.is_null() {
            *write_stream_out = write_id;
        }
    }
}

fn store_pair_port(read_stream: *mut Id, write_stream: *mut Id, port: i64) {
    let port_number = collections::number_int(port);
    unsafe {
        if !read_stream.is_null() && *read_stream != 0 {
            store_read_property(
                *read_stream,
                "kCFStreamPropertySocketRemotePortNumber".to_string(),
                port_number,
            );
        }
        if !write_stream.is_null() && *write_stream != 0 {
            store_write_property(
                *write_stream,
                "kCFStreamPropertySocketRemotePortNumber".to_string(),
                port_number,
            );
        }
    }
    release_if_nonzero(port_number);
}

extern "C" fn cf_stream_pair_to_host(
    _allocator: usize,
    host: Id,
    port: u32,
    read_stream: *mut Id,
    write_stream: *mut Id,
) {
    let host_text = if host != 0 && string::is_string(host) {
        string::get(host)
    } else {
        String::new()
    };
    create_socket_pair(
        read_stream,
        write_stream,
        Some("kCFStreamPropertySocketRemoteHostName"),
        host,
        SocketPairTarget::Host {
            host: host_text,
            port: port.min(u16::MAX as u32) as u16,
        },
    );
    store_pair_port(read_stream, write_stream, port as i64);
}

extern "C" fn cf_stream_pair_to_cf_host(
    _allocator: usize,
    host: Id,
    port: i32,
    read_stream: *mut Id,
    write_stream: *mut Id,
) {
    let host_text = network_host::host_name_of(host).unwrap_or_default();
    create_socket_pair(
        read_stream,
        write_stream,
        Some("kCFStreamPropertySocketRemoteHost"),
        host,
        SocketPairTarget::Host {
            host: host_text,
            port: port.clamp(0, u16::MAX as i32) as u16,
        },
    );
    store_pair_port(read_stream, write_stream, port as i64);
}

extern "C" fn cf_stream_pair_to_net_service(
    _allocator: usize,
    service: Id,
    read_stream: *mut Id,
    write_stream: *mut Id,
) {
    create_socket_pair(
        read_stream,
        write_stream,
        Some("kCFStreamPropertySocketRemoteNetService"),
        service,
        SocketPairTarget::Host {
            host: String::new(),
            port: 0,
        },
    );
}

extern "C" fn cf_stream_pair_with_socket(
    _allocator: usize,
    descriptor: i32,
    read_stream: *mut Id,
    write_stream: *mut Id,
) {
    create_socket_pair(
        read_stream,
        write_stream,
        None,
        0,
        SocketPairTarget::NativeDescriptor(descriptor),
    );
}

extern "C" fn cf_socket_stream_pair_set_security_protocol(
    socket_read_stream: Id,
    socket_write_stream: Id,
    security_protocol: i32,
) -> bool {
    let level_name = match security_protocol {
        SECURITY_PROTOCOL_NONE => "kCFStreamSocketSecurityLevelNone",
        SECURITY_PROTOCOL_SSLV2 => "kCFStreamSocketSecurityLevelSSLv2",
        SECURITY_PROTOCOL_SSLV3 => "kCFStreamSocketSecurityLevelSSLv3",
        SECURITY_PROTOCOL_NEGOTIATED_SSL => "kCFStreamSocketSecurityLevelNegotiatedSSL",
        _ => return false,
    };
    let level_string = string::make(level_name);
    let mut updated = false;
    if socket_read_stream != 0 {
        let _ = socket_pair_tls::set_property(socket_read_stream, "kCFStreamPropertySocketSecurityLevel", level_string);
        updated |= store_read_property(
            socket_read_stream,
            "kCFStreamPropertySocketSecurityLevel".to_string(),
            level_string,
        );
    }
    if socket_write_stream != 0 {
        let _ = socket_pair_tls::set_property(
            socket_write_stream,
            "kCFStreamPropertySocketSecurityLevel",
            level_string,
        );
        updated |= store_write_property(
            socket_write_stream,
            "kCFStreamPropertySocketSecurityLevel".to_string(),
            level_string,
        );
    }
    release_if_nonzero(level_string);
    updated
}

extern "C" fn cf_write_stream_get_type_id() -> usize {
    *WRITE_STREAM_TYPE_ID.get().unwrap_or(&0)
}

pub(super) extern "C" fn cf_write_stream_open(stream: Id) -> bool {
    if let Some(result) = streams::open_write_stream(stream) {
        return result;
    }
    if let Some(result) = socket_pair_tls::open_stream(stream, true) {
        return result;
    }
    let mut table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&stream) else {
        return false;
    };
    state.opened = true;
    state.failed = matches!(state.kind, StreamKind::Socket | StreamKind::Ftp);
    let failed = state.failed;
    drop(table);
    if failed {
        stream_clients::fail(stream, "NSPOSIXErrorDomain", NETWORK_UNREACHABLE);
        return stream_clients::is_heard(stream);
    }
    stream_clients::tell(stream, EVENT_OPEN_COMPLETED | EVENT_CAN_ACCEPT);
    true
}

pub(super) extern "C" fn cf_write_stream_write(stream: Id, buffer: *const u8, buffer_length: isize) -> isize {
    if let Some(result) = streams::write_to_stream(stream, buffer, buffer_length) {
        return result;
    }
    if let Some(result) = socket_pair_tls::write_stream(stream, buffer, buffer_length) {
        return result;
    }
    if buffer.is_null() || buffer_length < 0 {
        return -1;
    }
    let mut table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&stream) else {
        return -1;
    };
    if !state.opened || state.failed || state.closed {
        return -1;
    }
    let slice = unsafe { std::slice::from_raw_parts(buffer, buffer_length as usize) };
    state.written.extend_from_slice(slice);
    drop(table);
    stream_clients::tell(stream, EVENT_CAN_ACCEPT);
    buffer_length
}

pub(super) extern "C" fn cf_write_stream_close(stream: Id) {
    if streams::close_write_stream(stream) {
        return;
    }
    if socket_pair_tls::close_stream(stream, true) {
        return;
    }
    let mut table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&stream) {
        state.closed = true;
    }
}

pub(super) extern "C" fn cf_write_stream_can_accept(stream: Id) -> bool {
    if let Some(result) = streams::write_stream_can_accept(stream) {
        return result;
    }
    if let Some(result) = socket_pair_tls::can_accept(stream) {
        return result;
    }
    let table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    table
        .get(&stream)
        .is_some_and(|state| state.opened && !state.failed && !state.closed)
}

pub(super) extern "C" fn cf_write_stream_status(stream: Id) -> isize {
    if let Some(status) = streams::write_stream_status(stream) {
        return status;
    }
    if let Some(status) = socket_pair_tls::stream_status(stream, true) {
        return status;
    }
    let table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&stream) else {
        return STREAM_STATUS_ERROR;
    };
    if state.closed {
        STREAM_STATUS_CLOSED
    } else if state.failed {
        STREAM_STATUS_ERROR
    } else if !state.opened {
        STREAM_STATUS_NOT_OPEN
    } else {
        STREAM_STATUS_OPEN
    }
}

pub(super) extern "C" fn cf_write_stream_copy_property(stream: Id, property_name: Id) -> Id {
    if property_name == 0 {
        return 0;
    }
    let name = string::get(property_name);
    if let Some(found) = streams::write_stream_copy_property(stream, &name) {
        return found;
    }
    if let Some(found) = socket_pair_tls::copy_property(stream, &name) {
        return found;
    }
    let table = write_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let found = table
        .get(&stream)
        .and_then(|state| state.properties.get(&name).copied())
        .unwrap_or(0);
    retain_if_nonzero(found)
}

pub(super) extern "C" fn cf_write_stream_set_property(stream: Id, property_name: Id, property_value: Id) -> bool {
    if stream == 0 || property_name == 0 {
        return false;
    }
    let name = string::get(property_name);
    if let Some(result) = streams::write_stream_set_property(stream, &name, property_value) {
        return result;
    }
    if let Some(false) = socket_pair_tls::set_property(stream, &name, property_value) {
        return false;
    }
    store_write_property(stream, name, property_value)
}

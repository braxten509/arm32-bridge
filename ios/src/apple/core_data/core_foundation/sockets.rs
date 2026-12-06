//! CoreFoundation `CFSocket` wrapper and in-process socket name registry.
//!
//! Used by `super::register` at startup and by `super::streams` (`CFSocketSignature`). Supports
//! creating, binding, connecting, and sending on local/loopback native sockets while keeping
//! non-loopback network traffic safely offline, plus an in-process name-registry table for
//! `CFSocketRegisterValue`/`CFSocketRegisterSocketSignature` round-trips.
//!
//! Uses `super::run_loop_extras`, `crate::apple::core_data::{data, plist, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: error/flag constants, C ABI `CFSocketContext` and `CFSocketSignature`,
//! socket and registry state tables, `register`, address/loopback helpers, and all 26 `CFSocket*`
//! C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::run_loop_sources::create_simple_source;
use crate::apple::core_data::data;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const SOCKET_SUCCESS: isize = 0;
const SOCKET_ERROR: isize = -1;
const INVALID_NATIVE_SOCKET: i32 = -1;
const FLAG_AUTOMATICALLY_REENABLE_READ: usize = 1 << 0;
const FLAG_CLOSE_ON_INVALIDATE: usize = 1 << 7;
const AF_INET_FAMILY: i32 = libc::AF_INET;
const AF_INET6_FAMILY: i32 = libc::AF_INET6;
const AF_UNIX_FAMILY: i32 = libc::AF_UNIX;

/// C ABI layout of `CFSocketContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFSocketContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

/// C ABI layout of `CFSocketSignature`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFSocketSignature {
    pub protocol_family: i32,
    pub socket_type: i32,
    pub protocol: i32,
    pub address: Id,
}

struct SocketState {
    native: i32,
    flags: usize,
    callback_types: usize,
    callout: Option<extern "C" fn(Id, usize, Id, usize, usize)>,
    context: CFSocketContext,
    local_address: Option<Vec<u8>>,
    peer_address: Option<Vec<u8>>,
    valid: bool,
}

static SOCKET_CLASS: OnceLock<Class> = OnceLock::new();
static SOCKET_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn sockets() -> &'static Mutex<HashMap<Id, SocketState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SocketState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFSocket` and all 26 `CFSocket*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("__CFSocket", "NSObject", OBJECT_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    SOCKET_CLASS.set(class).ok();
    SOCKET_TYPE_ID.set(type_id).ok();

    registry.function("CFSocketConnectToAddress", cf_socket_connect_to_address as usize);
    registry.function("CFSocketCopyAddress", cf_socket_copy_address as usize);
    registry.function("CFSocketCopyPeerAddress", cf_socket_copy_peer_address as usize);
    registry.function("CFSocketCreate", cf_socket_create as usize);
    registry.function(
        "CFSocketCreateConnectedToSocketSignature",
        cf_socket_create_connected_to_signature as usize,
    );
    registry.function("CFSocketCreateRunLoopSource", cf_socket_create_source as usize);
    registry.function("CFSocketCreateWithNative", cf_socket_create_with_native as usize);
    registry.function(
        "CFSocketCreateWithSocketSignature",
        cf_socket_create_with_signature as usize,
    );
    registry.function("CFSocketDisableCallBacks", cf_socket_disable_callbacks as usize);
    registry.function("CFSocketEnableCallBacks", cf_socket_enable_callbacks as usize);
    registry.function("CFSocketGetContext", cf_socket_get_context as usize);
    registry.function("CFSocketGetNative", cf_socket_get_native as usize);
    registry.function("CFSocketGetSocketFlags", cf_socket_get_flags as usize);
    registry.function("CFSocketGetTypeID", cf_socket_get_type_id as usize);
    registry.function("CFSocketInvalidate", cf_socket_invalidate as usize);
    registry.function("CFSocketIsValid", cf_socket_is_valid as usize);
    registry.function("CFSocketSendData", cf_socket_send_data as usize);
    registry.function("CFSocketSetAddress", cf_socket_set_address as usize);
    registry.function("CFSocketSetSocketFlags", cf_socket_set_flags as usize);
}

fn clean_up_socket(object_id: Id) {
    let removed = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.valid && state.flags & FLAG_CLOSE_ON_INVALIDATE != 0 && state.native >= 0 {
            unsafe { libc::close(state.native) };
        }
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

fn darwin_family_to_linux(family: i32) -> i32 {
    match family {
        30 => AF_INET6_FAMILY,
        other => other,
    }
}

/// Converts a Darwin/BSD sockaddr (which begins with `{ len: u8, family: u8 }`) or Linux sockaddr
/// into a Linux `sockaddr` buffer suitable for `bind`/`connect`/`sendto`.
fn to_linux_sockaddr(bytes: &[u8]) -> Option<(Vec<u8>, bool)> {
    if bytes.len() < 4 {
        return None;
    }
    let bsd_len = bytes[0] as usize;
    let bsd_family = bytes[1] as i32;
    let is_bsd_format = bsd_len >= 4 && bsd_len <= bytes.len() && matches!(bsd_family, 1 | 2 | 30);
    let mut out = bytes.to_vec();
    let family = if is_bsd_format {
        let linux_family = darwin_family_to_linux(bsd_family) as u16;
        let family_bytes = linux_family.to_ne_bytes();
        out[0] = family_bytes[0];
        out[1] = family_bytes[1];
        linux_family as i32
    } else {
        u16::from_ne_bytes([bytes[0], bytes[1]]) as i32
    };
    let is_local = is_loopback_linux_sockaddr(family, &out);
    Some((out, is_local))
}

fn is_loopback_linux_sockaddr(family: i32, sockaddr: &[u8]) -> bool {
    match family {
        AF_UNIX_FAMILY => {
            // Reject abstract namespace sockets and host service sockets outside the temp directory.
            if sockaddr.len() <= 2 || sockaddr[2] == 0 {
                return false;
            }
            let path_bytes = &sockaddr[2..];
            let end = path_bytes
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(path_bytes.len());
            let Ok(text) = std::str::from_utf8(&path_bytes[..end]) else {
                return false;
            };
            let path = std::path::Path::new(text);
            let has_parent = path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir));
            !has_parent && path.starts_with(std::env::temp_dir())
        }
        AF_INET_FAMILY if sockaddr.len() >= 8 => sockaddr[4] == 127,
        AF_INET6_FAMILY if sockaddr.len() >= 24 => sockaddr[8..24] == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        _ => false,
    }
}

fn peer_is_offline_safe(native: i32) -> bool {
    if native < 0 {
        return false;
    }
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let status = unsafe { libc::getpeername(native, &mut storage as *mut _ as *mut libc::sockaddr, &mut length) };
    if status != 0 || (length as usize) < 2 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(&storage as *const _ as *const u8, length as usize) };
    let family = u16::from_ne_bytes([bytes[0], bytes[1]]) as i32;
    is_loopback_linux_sockaddr(family, bytes)
}

fn socket_address_bytes(native: i32, peer: bool) -> Option<Vec<u8>> {
    if native < 0 {
        return None;
    }
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let status = unsafe {
        if peer {
            libc::getpeername(native, &mut storage as *mut _ as *mut libc::sockaddr, &mut length)
        } else {
            libc::getsockname(native, &mut storage as *mut _ as *mut libc::sockaddr, &mut length)
        }
    };
    if status != 0 || length == 0 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(&storage as *const _ as *const u8, length as usize) };
    Some(slice.to_vec())
}

extern "C" fn cf_socket_get_type_id() -> usize {
    *SOCKET_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_socket_create_with_native(
    _allocator: usize,
    native: i32,
    callback_types: usize,
    callout: Option<extern "C" fn(Id, usize, Id, usize, usize)>,
    context: *const CFSocketContext,
) -> Id {
    if native < 0 {
        return 0;
    }
    let Some(&class) = SOCKET_CLASS.get() else {
        return 0;
    };
    let mut stored = if context.is_null() {
        CFSocketContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let object_id = runtime::alloc_instance(class);
    sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            SocketState {
                native,
                flags: FLAG_AUTOMATICALLY_REENABLE_READ | FLAG_CLOSE_ON_INVALIDATE,
                callback_types,
                callout,
                context: stored,
                local_address: None,
                peer_address: None,
                valid: true,
            },
        );
    counted::track(object_id, clean_up_socket);
    object_id
}

extern "C" fn cf_socket_create(
    allocator: usize,
    protocol_family: i32,
    socket_type: i32,
    protocol: i32,
    callback_types: usize,
    callout: Option<extern "C" fn(Id, usize, Id, usize, usize)>,
    context: *const CFSocketContext,
) -> Id {
    let family = if protocol_family == 0 {
        AF_INET_FAMILY
    } else {
        darwin_family_to_linux(protocol_family)
    };
    let kind = if socket_type == 0 {
        libc::SOCK_STREAM
    } else {
        socket_type
    };
    let native = unsafe { libc::socket(family, kind, protocol) };
    if native < 0 {
        return 0;
    }
    cf_socket_create_with_native(allocator, native, callback_types, callout, context)
}

extern "C" fn cf_socket_create_with_signature(
    allocator: usize,
    signature: *const CFSocketSignature,
    callback_types: usize,
    callout: Option<extern "C" fn(Id, usize, Id, usize, usize)>,
    context: *const CFSocketContext,
) -> Id {
    if signature.is_null() {
        return 0;
    }
    let sig = unsafe { *signature };
    let sock = cf_socket_create(
        allocator,
        sig.protocol_family,
        sig.socket_type,
        sig.protocol,
        callback_types,
        callout,
        context,
    );
    if sock != 0 && sig.address != 0 && cf_socket_set_address(sock, sig.address) != SOCKET_SUCCESS {
        cf_socket_invalidate(sock);
        counted::release(sock);
        return 0;
    }
    sock
}

extern "C" fn cf_socket_create_connected_to_signature(
    allocator: usize,
    signature: *const CFSocketSignature,
    callback_types: usize,
    callout: Option<extern "C" fn(Id, usize, Id, usize, usize)>,
    context: *const CFSocketContext,
    timeout: f64,
) -> Id {
    if signature.is_null() {
        return 0;
    }
    let sig = unsafe { *signature };
    let sock = cf_socket_create(
        allocator,
        sig.protocol_family,
        sig.socket_type,
        sig.protocol,
        callback_types,
        callout,
        context,
    );
    if sock != 0 && sig.address != 0 && cf_socket_connect_to_address(sock, sig.address, timeout) != SOCKET_SUCCESS {
        cf_socket_invalidate(sock);
        counted::release(sock);
        return 0;
    }
    sock
}

extern "C" fn cf_socket_set_address(socket: Id, address: Id) -> isize {
    if address == 0 {
        return SOCKET_ERROR;
    }
    let raw = data::bytes(address);
    let Some((linux_addr, is_local)) = to_linux_sockaddr(&raw) else {
        return SOCKET_ERROR;
    };
    if !is_local {
        return SOCKET_ERROR;
    }
    let native = cf_socket_get_native(socket);
    if native < 0 {
        return SOCKET_ERROR;
    }
    let status = unsafe {
        libc::bind(
            native,
            linux_addr.as_ptr() as *const libc::sockaddr,
            linux_addr.len() as libc::socklen_t,
        )
    };
    if status != 0 {
        return SOCKET_ERROR;
    }
    if let Some(state) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&socket)
    {
        state.local_address = Some(raw);
    }
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_connect_to_address(socket: Id, address: Id, _timeout: f64) -> isize {
    if address == 0 {
        return SOCKET_ERROR;
    }
    let raw = data::bytes(address);
    let Some((linux_addr, is_local)) = to_linux_sockaddr(&raw) else {
        return SOCKET_ERROR;
    };
    if !is_local {
        return SOCKET_ERROR;
    }
    let native = cf_socket_get_native(socket);
    if native < 0 {
        return SOCKET_ERROR;
    }
    let status = unsafe {
        libc::connect(
            native,
            linux_addr.as_ptr() as *const libc::sockaddr,
            linux_addr.len() as libc::socklen_t,
        )
    };
    if status != 0 {
        return SOCKET_ERROR;
    }
    if let Some(state) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&socket)
    {
        state.peer_address = Some(raw);
    }
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_copy_address(socket: Id) -> Id {
    let (native, cached) = {
        let table = sockets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&socket).filter(|state| state.valid) else {
            return 0;
        };
        (state.native, state.local_address.clone())
    };
    socket_address_bytes(native, false)
        .or(cached)
        .map_or(0, |bytes| data::make(&bytes))
}

extern "C" fn cf_socket_copy_peer_address(socket: Id) -> Id {
    let (native, cached) = {
        let table = sockets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&socket).filter(|state| state.valid) else {
            return 0;
        };
        (state.native, state.peer_address.clone())
    };
    socket_address_bytes(native, true)
        .or(cached)
        .map_or(0, |bytes| data::make(&bytes))
}

extern "C" fn cf_socket_send_data(socket: Id, address: Id, payload: Id, _timeout: f64) -> isize {
    let native = cf_socket_get_native(socket);
    if native < 0 || payload == 0 {
        return SOCKET_ERROR;
    }
    let bytes = data::bytes(payload);
    let sent = if address != 0 {
        let raw = data::bytes(address);
        let Some((linux_addr, is_local)) = to_linux_sockaddr(&raw) else {
            return SOCKET_ERROR;
        };
        if !is_local {
            return SOCKET_ERROR;
        }
        unsafe {
            libc::sendto(
                native,
                bytes.as_ptr() as *const libc::c_void,
                bytes.len(),
                0,
                linux_addr.as_ptr() as *const libc::sockaddr,
                linux_addr.len() as libc::socklen_t,
            )
        }
    } else {
        if !peer_is_offline_safe(native) {
            return SOCKET_ERROR;
        }
        unsafe { libc::send(native, bytes.as_ptr() as *const libc::c_void, bytes.len(), 0) }
    };
    if sent < 0 {
        SOCKET_ERROR
    } else {
        SOCKET_SUCCESS
    }
}

extern "C" fn cf_socket_create_source(_allocator: usize, socket: Id, order: isize) -> Id {
    if socket == 0 {
        return 0;
    }
    create_simple_source(order, socket, None)
}

extern "C" fn cf_socket_enable_callbacks(socket: Id, callback_types: usize) {
    if let Some(state) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&socket)
    {
        state.callback_types |= callback_types;
        let _ = state.callout;
    }
}

extern "C" fn cf_socket_disable_callbacks(socket: Id, callback_types: usize) {
    if let Some(state) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&socket)
    {
        state.callback_types &= !callback_types;
    }
}

extern "C" fn cf_socket_get_context(socket: Id, context: *mut CFSocketContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&socket)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_socket_get_native(socket: Id) -> i32 {
    sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&socket)
        .filter(|state| state.valid)
        .map_or(INVALID_NATIVE_SOCKET, |state| state.native)
}

extern "C" fn cf_socket_get_flags(socket: Id) -> usize {
    sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&socket)
        .map_or(0, |state| state.flags)
}

extern "C" fn cf_socket_set_flags(socket: Id, flags: usize) {
    if let Some(state) = sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&socket)
    {
        state.flags = flags;
    }
}

extern "C" fn cf_socket_is_valid(socket: Id) -> bool {
    sockets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&socket)
        .is_some_and(|state| state.valid)
}

extern "C" fn cf_socket_invalidate(socket: Id) {
    let to_close = {
        let mut table = sockets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&socket).and_then(|state| {
            let was_valid = std::mem::replace(&mut state.valid, false);
            (was_valid && state.flags & FLAG_CLOSE_ON_INVALIDATE != 0 && state.native >= 0).then_some(state.native)
        })
    };
    if let Some(native) = to_close {
        unsafe { libc::close(native) };
    }
}

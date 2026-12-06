//! CoreFoundation `CFSocket` in-process name registry and default port configuration.
//!
//! Used by `super::register` at startup to provide offline-safe value and socket-signature
//! registration (`CFSocketRegister*`, `CFSocketCopyRegistered*`, `CFSocketUnregister`).
//!
//! Uses `super::sockets::CFSocketSignature`, `crate::apple::core_data::{data, plist, string}`,
//! `crate::apple_objects::runtime::Id`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: status/port constants, registry tables, `register`, and the 7
//! name-registry `CFSocket*` C entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};

use super::sockets::CFSocketSignature;
use crate::apple::core_data::{data, plist, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const SOCKET_SUCCESS: isize = 0;
const SOCKET_ERROR: isize = -1;
const DEFAULT_NAME_REGISTRY_PORT: u16 = 2454;

#[derive(Clone)]
struct RegisteredSignature {
    protocol_family: i32,
    socket_type: i32,
    protocol: i32,
    address: Vec<u8>,
}

static NAME_REGISTRY_PORT: AtomicU16 = AtomicU16::new(DEFAULT_NAME_REGISTRY_PORT);

fn registered_values() -> &'static Mutex<HashMap<String, plist::Value>> {
    static TABLE: OnceLock<Mutex<HashMap<String, plist::Value>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn registered_signatures() -> &'static Mutex<HashMap<String, RegisteredSignature>> {
    static TABLE: OnceLock<Mutex<HashMap<String, RegisteredSignature>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the 7 `CFSocket` name-registry C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFSocketCopyRegisteredSocketSignature",
        cf_socket_copy_registered_signature as usize,
    );
    registry.function("CFSocketCopyRegisteredValue", cf_socket_copy_registered_value as usize);
    registry.function(
        "CFSocketGetDefaultNameRegistryPortNumber",
        cf_socket_get_default_port as usize,
    );
    registry.function("CFSocketRegisterSocketSignature", cf_socket_register_signature as usize);
    registry.function("CFSocketRegisterValue", cf_socket_register_value as usize);
    registry.function(
        "CFSocketSetDefaultNameRegistryPortNumber",
        cf_socket_set_default_port as usize,
    );
    registry.function("CFSocketUnregister", cf_socket_unregister as usize);
}

extern "C" fn cf_socket_get_default_port() -> u16 {
    NAME_REGISTRY_PORT.load(Ordering::Relaxed)
}

extern "C" fn cf_socket_set_default_port(port: u16) {
    NAME_REGISTRY_PORT.store(port, Ordering::Relaxed);
}

extern "C" fn cf_socket_register_value(
    _name_server: *const CFSocketSignature,
    _timeout: f64,
    name: Id,
    value: Id,
) -> isize {
    if name == 0 {
        return SOCKET_ERROR;
    }
    let Some(converted) = plist::from_object(value) else {
        return SOCKET_ERROR;
    };
    registered_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(string::get(name), converted);
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_copy_registered_value(
    _name_server: *const CFSocketSignature,
    _timeout: f64,
    name: Id,
    value_out: *mut Id,
    name_server_address_out: *mut Id,
) -> isize {
    if name == 0 {
        return SOCKET_ERROR;
    }
    let found = registered_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&string::get(name))
        .cloned();
    let Some(value) = found else {
        return SOCKET_ERROR;
    };
    if !value_out.is_null() {
        unsafe { *value_out = plist::to_immutable_object(&value) };
    }
    if !name_server_address_out.is_null() {
        unsafe { *name_server_address_out = data::make(&[]) };
    }
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_register_signature(
    _name_server: *const CFSocketSignature,
    _timeout: f64,
    name: Id,
    signature: *const CFSocketSignature,
) -> isize {
    if name == 0 || signature.is_null() {
        return SOCKET_ERROR;
    }
    let sig = unsafe { *signature };
    let address = if sig.address == 0 {
        Vec::new()
    } else {
        data::bytes(sig.address)
    };
    registered_signatures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            string::get(name),
            RegisteredSignature {
                protocol_family: sig.protocol_family,
                socket_type: sig.socket_type,
                protocol: sig.protocol,
                address,
            },
        );
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_copy_registered_signature(
    _name_server: *const CFSocketSignature,
    _timeout: f64,
    name: Id,
    signature_out: *mut CFSocketSignature,
    name_server_address_out: *mut Id,
) -> isize {
    if name == 0 {
        return SOCKET_ERROR;
    }
    let found = registered_signatures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&string::get(name))
        .cloned();
    let Some(entry) = found else {
        return SOCKET_ERROR;
    };
    if !signature_out.is_null() {
        unsafe {
            *signature_out = CFSocketSignature {
                protocol_family: entry.protocol_family,
                socket_type: entry.socket_type,
                protocol: entry.protocol,
                address: data::make(&entry.address),
            };
        }
    }
    if !name_server_address_out.is_null() {
        unsafe { *name_server_address_out = data::make(&[]) };
    }
    SOCKET_SUCCESS
}

extern "C" fn cf_socket_unregister(_name_server: *const CFSocketSignature, _timeout: f64, name: Id) -> isize {
    if name == 0 {
        return SOCKET_ERROR;
    }
    let key = string::get(name);
    let removed_value = registered_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key)
        .is_some();
    let removed_signature = registered_signatures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key)
        .is_some();
    if removed_value || removed_signature {
        SOCKET_SUCCESS
    } else {
        SOCKET_ERROR
    }
}

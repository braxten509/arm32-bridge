//! Android `AMediaDrm_*` core state, dispatch, and event listener bridge (23 API 28 functions).
//!
//! Used by `super::handler`, `super::drm_requests`, and `super::drm_crypto`. Uses
//! `super::{drm_crypto, drm_requests, host}` and `crate::engine::{log, runtime}`.
//!
//! Owns the `DrmEntry` handle table with atomic single-release teardown, serializes host
//! operations that return borrowed pointers, routes asynchronous DRM event callbacks through an
//! independent listener table, and dispatches all 23 `AMediaDrm_*` functions.
//!
//! Main parts, in order: `HostByteArray`/`HostKeyValue` layouts, `DrmEntry` and listener tables,
//! `handler` dispatch, and `event_listener_trampoline`/`set_on_event_listener`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::drm_crypto::{cipher_operation, get_property_byte_array, get_property_string, sign_message, verify_message};
use super::drm_requests::{
    get_key_request, get_provision_request, get_secure_stops, open_session, provide_key_response, query_key_status,
};
use super::host::{
    copy_bytes_to_guest, mapped_range, next_handle, read_guest_text, read_optional_guest_text, resolve_symbol,
    AMEDIA_ERROR_INVALID_OBJECT, AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::log;
use crate::engine::runtime::{self, heap, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct HostByteArray {
    pub(super) pointer: *const u8,
    pub(super) length: usize,
}

impl Default for HostByteArray {
    fn default() -> Self {
        Self {
            pointer: std::ptr::null(),
            length: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct HostKeyValue {
    pub(super) key: *const c_char,
    pub(super) value: *const c_char,
}

impl Default for HostKeyValue {
    fn default() -> Self {
        Self {
            key: std::ptr::null(),
            value: std::ptr::null(),
        }
    }
}

#[derive(Default)]
pub(super) struct DrmGuestBuffers {
    pub(super) owned_allocations: Vec<u32>,
    pub(super) key_request_guest: Option<u32>,
    pub(super) provision_request_guest: Option<u32>,
    pub(super) provision_url_guest: Option<u32>,
    pub(super) property_string_guest: Option<u32>,
    pub(super) property_bytes_guest: Option<u32>,
    pub(super) key_status_allocations: Vec<u32>,
    pub(super) secure_stops_allocations: Vec<u32>,
}

impl DrmGuestBuffers {
    fn free_all(&mut self) {
        free_list(&mut self.owned_allocations);
        free_slot(&mut self.key_request_guest);
        free_slot(&mut self.provision_request_guest);
        free_slot(&mut self.provision_url_guest);
        free_slot(&mut self.property_string_guest);
        free_slot(&mut self.property_bytes_guest);
        free_list(&mut self.key_status_allocations);
        free_list(&mut self.secure_stops_allocations);
    }
}

pub(super) struct DrmEntry {
    pub(super) host: usize,
    pub(super) closing: AtomicBool,
    pub(super) operation_lock: Mutex<()>,
    pub(super) buffers: Mutex<DrmGuestBuffers>,
}

impl DrmEntry {
    fn new(host: usize) -> Self {
        Self {
            host,
            closing: AtomicBool::new(false),
            operation_lock: Mutex::new(()),
            buffers: Mutex::new(DrmGuestBuffers::default()),
        }
    }
}

fn drms() -> &'static Mutex<HashMap<u32, Arc<DrmEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<DrmEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Maps host `AMediaDrm*` -> `(guest_handle, guest_listener)` independently of `operation_lock`.
fn active_listeners() -> &'static Mutex<HashMap<usize, (u32, u32)>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, (u32, u32)>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn free_slot(slot: &mut Option<u32>) {
    if let Some(address) = slot.take() {
        if address != 0 {
            heap().free(address);
        }
    }
}

pub(super) fn free_list(addresses: &mut Vec<u32>) {
    for address in addresses.drain(..) {
        if address != 0 {
            heap().free(address);
        }
    }
}

pub(super) fn lookup_drm(handle: u32) -> Option<Arc<DrmEntry>> {
    drms()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .filter(|entry| !entry.closing.load(Ordering::Acquire))
        .map(Arc::clone)
}

pub(super) fn read_guest_byte_array(address: u32) -> Option<HostByteArray> {
    if !mapped_range(address, 8) {
        return None;
    }
    let memory = mem();
    let data = memory.read_u32(address);
    let length = memory.read_u32(address + 4);
    if length > 0 && !mapped_range(data, u64::from(length)) {
        return None;
    }
    Some(HostByteArray {
        pointer: memory.host_or_null(data),
        length: length as usize,
    })
}

/// Dispatches all 23 Android API 28 `AMediaDrm_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaDrm_isCryptoSchemeSupported" => handler!(|uc, args| {
            let (uuid_address, mime_address) = (args.u32(), args.u32());
            if !mapped_range(uuid_address, 16) {
                return Ret::U32(0);
            }
            let Some(mime) = read_optional_guest_text(mime_address) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaDrm_isCryptoSchemeSupported") else {
                return Ret::U32(0);
            };
            let mut uuid = [0u8; 16];
            uuid.copy_from_slice(mem().bytes(uuid_address, 16));
            let call: extern "C" fn(*const u8, *const c_char) -> bool = unsafe { std::mem::transmute(symbol) };
            let supported = without_gil(move || {
                let mime_pointer = mime.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
                call(uuid.as_ptr(), mime_pointer)
            });
            Ret::U32(u32::from(supported))
        }),
        "AMediaDrm_createByUUID" => handler!(|uc, args| {
            let uuid_address = args.u32();
            if !mapped_range(uuid_address, 16) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaDrm_createByUUID") else {
                return Ret::U32(0);
            };
            let mut uuid = [0u8; 16];
            uuid.copy_from_slice(mem().bytes(uuid_address, 16));
            let call: extern "C" fn(*const u8) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let created = without_gil(move || call(uuid.as_ptr()));
            if created.is_null() {
                return Ret::U32(0);
            }
            let handle = next_handle();
            drms()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(handle, Arc::new(DrmEntry::new(created as usize)));
            Ret::U32(handle)
        }),
        "AMediaDrm_release" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::Void;
            }
            let removed = drms()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(entry) = removed else {
                return Ret::Void;
            };
            if entry.closing.swap(true, Ordering::AcqRel) {
                return Ret::Void;
            }
            let entry_for_release = Arc::clone(&entry);
            if let Some(symbol) = resolve_symbol("AMediaDrm_release") {
                let call: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(symbol) };
                without_gil(move || {
                    let _serial = entry_for_release
                        .operation_lock
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    call(entry_for_release.host as *mut c_void);
                });
            }
            active_listeners()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&entry.host);
            entry
                .buffers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .free_all();
            Ret::Void
        }),
        "AMediaDrm_setOnEventListener" => {
            handler!(|uc, args| { Ret::U32(set_on_event_listener(args.u32(), args.u32()) as u32) })
        }
        "AMediaDrm_openSession" => handler!(|uc, args| { Ret::U32(open_session(args.u32(), args.u32()) as u32) }),
        "AMediaDrm_closeSession" | "AMediaDrm_removeKeys" | "AMediaDrm_releaseSecureStops" => handler!(|uc, args| {
            let (handle, byte_array_address) = (args.u32(), args.u32());
            let Some(entry) = lookup_drm(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(host_array) = read_guest_byte_array(byte_array_address) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let pointer_address = host_array.pointer as usize;
            let length = host_array.length;
            let call: extern "C" fn(*mut c_void, *const HostByteArray) -> i32 = unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || {
                let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                if entry.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                let array = HostByteArray {
                    pointer: pointer_address as *const u8,
                    length,
                };
                call(entry.host as *mut c_void, &array)
            });
            Ret::U32(status as u32)
        }),
        "AMediaDrm_restoreKeys" => handler!(|uc, args| {
            let (handle, session_address, key_set_address) = (args.u32(), args.u32(), args.u32());
            let Some(entry) = lookup_drm(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let (Some(session), Some(key_set)) = (
                read_guest_byte_array(session_address),
                read_guest_byte_array(key_set_address),
            ) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaDrm_restoreKeys") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let (session_pointer, session_length) = (session.pointer as usize, session.length);
            let (key_pointer, key_length) = (key_set.pointer as usize, key_set.length);
            let call: extern "C" fn(*mut c_void, *const HostByteArray, *const HostByteArray) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || {
                let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                if entry.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                let host_session = HostByteArray {
                    pointer: session_pointer as *const u8,
                    length: session_length,
                };
                let host_key_set = HostByteArray {
                    pointer: key_pointer as *const u8,
                    length: key_length,
                };
                call(entry.host as *mut c_void, &host_session, &host_key_set)
            });
            Ret::U32(status as u32)
        }),
        "AMediaDrm_getKeyRequest" => handler!(|uc, args| {
            let (
                handle,
                scope_address,
                init_address,
                init_size,
                mime_address,
                key_type,
                optional_address,
                optional_count,
                request_out,
                request_size_out,
            ) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.i32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            Ret::U32(get_key_request(
                handle,
                scope_address,
                init_address,
                init_size,
                mime_address,
                key_type,
                optional_address,
                optional_count,
                request_out,
                request_size_out,
            ) as u32)
        }),
        "AMediaDrm_provideKeyResponse" => handler!(|uc, args| {
            let (handle, scope_address, response_address, response_size, key_set_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(provide_key_response(handle, scope_address, response_address, response_size, key_set_out) as u32)
        }),
        "AMediaDrm_queryKeyStatus" => handler!(|uc, args| {
            let (handle, session_address, pairs_address, count_address) =
                (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(query_key_status(handle, session_address, pairs_address, count_address) as u32)
        }),
        "AMediaDrm_getProvisionRequest" => handler!(|uc, args| {
            let (handle, request_out, size_out, url_out) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(get_provision_request(handle, request_out, size_out, url_out) as u32)
        }),
        "AMediaDrm_provideProvisionResponse" => handler!(|uc, args| {
            let (handle, response_address, response_size) = (args.u32(), args.u32(), args.u32());
            let Some(entry) = lookup_drm(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            if response_size > 0 && !mapped_range(response_address, u64::from(response_size)) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaDrm_provideProvisionResponse") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_response = mem().host_or_null(response_address) as usize;
            let call: extern "C" fn(*mut c_void, *const u8, usize) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || {
                let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                if entry.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(
                    entry.host as *mut c_void,
                    host_response as *const u8,
                    response_size as usize,
                )
            }) as u32)
        }),
        "AMediaDrm_getSecureStops" => handler!(|uc, args| {
            let (handle, stops_address, count_address) = (args.u32(), args.u32(), args.u32());
            Ret::U32(get_secure_stops(handle, stops_address, count_address) as u32)
        }),
        "AMediaDrm_getPropertyString" => {
            handler!(|uc, args| { Ret::U32(get_property_string(args.u32(), args.u32(), args.u32()) as u32) })
        }
        "AMediaDrm_getPropertyByteArray" => {
            handler!(|uc, args| { Ret::U32(get_property_byte_array(args.u32(), args.u32(), args.u32()) as u32) })
        }
        "AMediaDrm_setPropertyString" => handler!(|uc, args| {
            let (handle, name_address, value_address) = (args.u32(), args.u32(), args.u32());
            let Some(entry) = lookup_drm(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let (Some(property_name), Some(property_value)) =
                (read_guest_text(name_address), read_guest_text(value_address))
            else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaDrm_setPropertyString") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *const c_char) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || {
                let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                if entry.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(
                    entry.host as *mut c_void,
                    property_name.as_ptr(),
                    property_value.as_ptr(),
                )
            }) as u32)
        }),
        "AMediaDrm_setPropertyByteArray" => handler!(|uc, args| {
            let (handle, name_address, value_address, value_size) = (args.u32(), args.u32(), args.u32(), args.u32());
            let Some(entry) = lookup_drm(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(property_name) = read_guest_text(name_address) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            if value_size > 0 && !mapped_range(value_address, u64::from(value_size)) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaDrm_setPropertyByteArray") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_value = mem().host_or_null(value_address) as usize;
            let call: extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || {
                let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                if entry.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(
                    entry.host as *mut c_void,
                    property_name.as_ptr(),
                    host_value as *const u8,
                    value_size as usize,
                )
            }) as u32)
        }),
        "AMediaDrm_encrypt" | "AMediaDrm_decrypt" => handler!(|uc, args| {
            let (handle, session, algorithm, key_id, iv_address, input, output, data_size) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            Ret::U32(cipher_operation(
                uc.get_data().current_call,
                handle,
                session,
                algorithm,
                key_id,
                iv_address,
                input,
                output,
                data_size,
            ) as u32)
        }),
        "AMediaDrm_sign" => handler!(|uc, args| {
            let (handle, session, algorithm, key_id, message, message_size, signature, signature_size) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            Ret::U32(sign_message(
                handle,
                session,
                algorithm,
                key_id,
                message,
                message_size,
                signature,
                signature_size,
            ) as u32)
        }),
        "AMediaDrm_verify" => handler!(|uc, args| {
            let (handle, session, algorithm, key_id, message, message_size, signature, signature_size) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            Ret::U32(verify_message(
                handle,
                session,
                algorithm,
                key_id,
                message,
                message_size,
                signature,
                signature_size,
            ) as u32)
        }),
        _ => None,
    }
}

extern "C" fn event_listener_trampoline(
    host_drm: *mut c_void,
    host_session: *const HostByteArray,
    event_type: i32,
    extra: i32,
    data: *const u8,
    data_size: usize,
) {
    let found = active_listeners()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&(host_drm as usize))
        .copied();
    let Some((guest_drm, guest_listener)) = found else {
        return;
    };
    if guest_listener == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let (guest_session_struct, guest_session_bytes) = if host_session.is_null() {
        (0, 0)
    } else {
        let session = unsafe { *host_session };
        let bytes = copy_bytes_to_guest(session.pointer, session.length).unwrap_or(0);
        let struct_address = heap().malloc(8);
        if struct_address != 0 {
            let memory = mem();
            memory.write_u32(struct_address, bytes);
            memory.write_u32(struct_address + 4, session.length as u32);
        }
        (struct_address, bytes)
    };
    let guest_data = if data.is_null() || data_size == 0 {
        0
    } else {
        copy_bytes_to_guest(data, data_size).unwrap_or(0)
    };
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        guest_listener,
        &[
            guest_drm,
            guest_session_struct,
            event_type as u32,
            extra as u32,
            guest_data,
            data_size as u32,
        ],
    ) {
        log::line(&format!("[bridge] AMediaDrm event listener failed: {error}"));
    }
    if guest_session_struct != 0 {
        heap().free(guest_session_struct);
    }
    if guest_session_bytes != 0 {
        heap().free(guest_session_bytes);
    }
    if guest_data != 0 {
        heap().free(guest_data);
    }
}

fn set_on_event_listener(handle: u32, listener: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(symbol) = resolve_symbol("AMediaDrm_setOnEventListener") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    type EventListener = extern "C" fn(*mut c_void, *const HostByteArray, i32, i32, *const u8, usize);
    let call: extern "C" fn(*mut c_void, Option<EventListener>) -> i32 = unsafe { std::mem::transmute(symbol) };
    let trampoline = (listener != 0).then_some(event_listener_trampoline as EventListener);
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_OBJECT;
        }
        let previous = {
            let mut table = active_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
            let old = table.get(&entry.host).copied();
            if listener != 0 {
                table.insert(entry.host, (handle, listener));
            }
            old
        };
        let status = call(entry.host as *mut c_void, trampoline);
        let mut table = active_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
        if status == AMEDIA_OK {
            if listener == 0 {
                table.remove(&entry.host);
            } else {
                table.insert(entry.host, (handle, listener));
            }
        } else if let Some(saved) = previous {
            table.insert(entry.host, saved);
        } else {
            table.remove(&entry.host);
        }
        status
    })
}

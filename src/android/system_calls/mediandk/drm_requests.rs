//! Android `AMediaDrm` session, license request, provisioning, key-status, and secure-stop helpers.
//!
//! Used by `super::drm`. Uses `super::{drm, host}` and `crate::engine::runtime`.
//!
//! Copies every borrowed host byte slice and C string into owned Rust buffers while holding the
//! DRM entry's operation lock before publishing into 32-bit guest memory, and closes a freshly
//! opened host session if guest allocation fails.
//!
//! Main parts, in order: `open_session`, `get_key_request`, `provide_key_response`,
//! `query_key_status`, `get_provision_request`, and `get_secure_stops`.

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::drm::{free_list, lookup_drm, read_guest_byte_array, DrmEntry, HostByteArray, HostKeyValue};
use super::host::{
    copy_bytes_to_guest, mapped_range, read_guest_text, read_optional_guest_text, resolve_symbol,
    AMEDIA_ERROR_INVALID_OBJECT, AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNKNOWN, AMEDIA_ERROR_UNSUPPORTED,
    AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil};

fn copy_owned_bytes(bytes: &[u8]) -> Option<u32> {
    copy_bytes_to_guest(bytes.as_ptr(), bytes.len())
}

fn copy_host_bytes_owned(pointer: *const u8, length: usize) -> Option<Vec<u8>> {
    if pointer.is_null() {
        return None;
    }
    if length == 0 {
        return Some(Vec::new());
    }
    Some(unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec())
}

fn copy_host_text_owned(pointer: *const c_char) -> Option<Vec<u8>> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_bytes().to_vec())
}

fn close_host_session(entry: &Arc<DrmEntry>, session_bytes: Vec<u8>) {
    let Some(close_symbol) = resolve_symbol("AMediaDrm_closeSession") else {
        return;
    };
    let entry_for_close = Arc::clone(entry);
    let call: extern "C" fn(*mut c_void, *const HostByteArray) -> i32 = unsafe { std::mem::transmute(close_symbol) };
    without_gil(move || {
        let _serial = entry_for_close
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_close.closing.load(Ordering::Acquire) {
            return;
        }
        let array = HostByteArray {
            pointer: session_bytes.as_ptr(),
            length: session_bytes.len(),
        };
        let _ = call(entry_for_close.host as *mut c_void, &array);
    });
}

pub(super) fn open_session(handle: u32, session_out: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if !mapped_range(session_out, 8) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_openSession") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *mut HostByteArray) -> i32 = unsafe { std::mem::transmute(symbol) };
    let (status, owned_session) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None);
        }
        let mut session = HostByteArray::default();
        let status = call(entry_for_call.host as *mut c_void, &mut session);
        if status != AMEDIA_OK {
            return (status, None);
        }
        (AMEDIA_OK, copy_host_bytes_owned(session.pointer, session.length))
    });
    if status != AMEDIA_OK {
        return status;
    }
    let (guest_bytes, length) = match owned_session {
        None => (0, 0),
        Some(bytes) => {
            let Some(allocated) = copy_owned_bytes(&bytes) else {
                close_host_session(&entry, bytes);
                return AMEDIA_ERROR_UNKNOWN;
            };
            (allocated, bytes.len())
        }
    };
    if guest_bytes != 0 {
        entry
            .buffers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .owned_allocations
            .push(guest_bytes);
    }
    let memory = mem();
    memory.write_u32(session_out, guest_bytes);
    memory.write_u32(session_out + 4, length as u32);
    AMEDIA_OK
}

#[allow(clippy::too_many_arguments)]
pub(super) fn get_key_request(
    handle: u32,
    scope_address: u32,
    init_address: u32,
    init_size: u32,
    mime_address: u32,
    key_type: i32,
    optional_address: u32,
    optional_count: u32,
    request_out: u32,
    request_size_out: u32,
) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(scope) = read_guest_byte_array(scope_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if (init_size > 0 && !mapped_range(init_address, u64::from(init_size)))
        || !mapped_range(request_out, 4)
        || !mapped_range(request_size_out, 4)
    {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(mime) = read_optional_guest_text(mime_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    let mut owned_strings: Vec<(CString, CString)> = Vec::new();
    if optional_count > 0 {
        let Some(table_bytes) = u64::from(optional_count).checked_mul(8) else {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        };
        if !mapped_range(optional_address, table_bytes) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        let memory = mem();
        for index in 0..optional_count {
            let slot = optional_address + index * 8;
            let (Some(key), Some(value)) = (
                read_guest_text(memory.read_u32(slot)),
                read_guest_text(memory.read_u32(slot + 4)),
            ) else {
                return AMEDIA_ERROR_INVALID_PARAMETER;
            };
            owned_strings.push((key, value));
        }
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_getKeyRequest") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let (scope_pointer, scope_length) = (scope.pointer as usize, scope.length);
    let host_init = mem().host_or_null(init_address) as usize;
    let entry_for_call = Arc::clone(&entry);
    type GetKeyRequestCall = extern "C" fn(
        *mut c_void,
        *const HostByteArray,
        *const u8,
        usize,
        *const c_char,
        i32,
        *const HostKeyValue,
        usize,
        *mut *const u8,
        *mut usize,
    ) -> i32;
    let call: GetKeyRequestCall = unsafe { std::mem::transmute(symbol) };
    let (status, owned_request) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None);
        }
        let host_pairs: Vec<HostKeyValue> = owned_strings
            .iter()
            .map(|(key, value)| HostKeyValue {
                key: key.as_ptr(),
                value: value.as_ptr(),
            })
            .collect();
        let host_scope = HostByteArray {
            pointer: scope_pointer as *const u8,
            length: scope_length,
        };
        let mime_pointer = mime.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
        let pairs_pointer = if host_pairs.is_empty() {
            std::ptr::null()
        } else {
            host_pairs.as_ptr()
        };
        let mut request_pointer: *const u8 = std::ptr::null();
        let mut request_size: usize = 0;
        let status = call(
            entry_for_call.host as *mut c_void,
            &host_scope,
            host_init as *const u8,
            init_size as usize,
            mime_pointer,
            key_type,
            pairs_pointer,
            host_pairs.len(),
            &mut request_pointer,
            &mut request_size,
        );
        if status != AMEDIA_OK {
            return (status, None);
        }
        (AMEDIA_OK, copy_host_bytes_owned(request_pointer, request_size))
    });
    if status != AMEDIA_OK {
        return status;
    }
    let (guest_request, request_length) = match owned_request {
        None => (0, 0),
        Some(bytes) => {
            let Some(allocated) = copy_owned_bytes(&bytes) else {
                return AMEDIA_ERROR_UNKNOWN;
            };
            (allocated, bytes.len())
        }
    };
    let old = entry
        .buffers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .key_request_guest
        .replace(guest_request);
    if let Some(previous) = old {
        if previous != 0 {
            heap().free(previous);
        }
    }
    let memory = mem();
    memory.write_u32(request_out, guest_request);
    memory.write_u32(request_size_out, request_length as u32);
    AMEDIA_OK
}

pub(super) fn provide_key_response(
    handle: u32,
    scope_address: u32,
    response_address: u32,
    response_size: u32,
    key_set_out: u32,
) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(scope) = read_guest_byte_array(scope_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if (response_size > 0 && !mapped_range(response_address, u64::from(response_size)))
        || (key_set_out != 0 && !mapped_range(key_set_out, 8))
    {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_provideKeyResponse") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let (scope_pointer, scope_length) = (scope.pointer as usize, scope.length);
    let host_response = mem().host_or_null(response_address) as usize;
    let has_output = key_set_out != 0;
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *const HostByteArray, *const u8, usize, *mut HostByteArray) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_key_set) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None);
        }
        let host_scope = HostByteArray {
            pointer: scope_pointer as *const u8,
            length: scope_length,
        };
        let mut key_set = HostByteArray::default();
        let out_pointer = if has_output {
            &mut key_set as *mut HostByteArray
        } else {
            std::ptr::null_mut()
        };
        let status = call(
            entry_for_call.host as *mut c_void,
            &host_scope,
            host_response as *const u8,
            response_size as usize,
            out_pointer,
        );
        if status != AMEDIA_OK || !has_output {
            return (status, None);
        }
        (AMEDIA_OK, copy_host_bytes_owned(key_set.pointer, key_set.length))
    });
    if status != AMEDIA_OK {
        return status;
    }
    if key_set_out != 0 {
        let (guest_bytes, length) = match owned_key_set {
            None => (0, 0),
            Some(bytes) => {
                let Some(allocated) = copy_owned_bytes(&bytes) else {
                    return AMEDIA_ERROR_UNKNOWN;
                };
                (allocated, bytes.len())
            }
        };
        if guest_bytes != 0 {
            entry
                .buffers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .owned_allocations
                .push(guest_bytes);
        }
        let memory = mem();
        memory.write_u32(key_set_out, guest_bytes);
        memory.write_u32(key_set_out + 4, length as u32);
    }
    AMEDIA_OK
}

pub(super) fn query_key_status(handle: u32, session_address: u32, pairs_address: u32, count_address: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(session) = read_guest_byte_array(session_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if !mapped_range(count_address, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let capacity = mem().read_u32(count_address) as usize;
    if capacity > 0 {
        let Some(table_bytes) = (capacity as u64).checked_mul(8) else {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        };
        if !mapped_range(pairs_address, table_bytes) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_queryKeyStatus") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let (session_pointer, session_length) = (session.pointer as usize, session.length);
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *const HostByteArray, *mut HostKeyValue, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_pairs, returned_count) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, Vec::new(), 0);
        }
        let host_session = HostByteArray {
            pointer: session_pointer as *const u8,
            length: session_length,
        };
        let mut pairs = vec![HostKeyValue::default(); capacity];
        let mut count = capacity;
        let out_pointer = if capacity == 0 {
            std::ptr::null_mut()
        } else {
            pairs.as_mut_ptr()
        };
        let status = call(
            entry_for_call.host as *mut c_void,
            &host_session,
            out_pointer,
            &mut count,
        );
        if status != AMEDIA_OK {
            return (status, Vec::new(), count);
        }
        let written = count.min(capacity);
        let copied = pairs
            .iter()
            .take(written)
            .map(|pair| (copy_host_text_owned(pair.key), copy_host_text_owned(pair.value)))
            .collect();
        (AMEDIA_OK, copied, count)
    });
    if status == AMEDIA_ERROR_INVALID_OBJECT {
        return status;
    }
    mem().write_u32(count_address, returned_count as u32);
    if status != AMEDIA_OK {
        return status;
    }
    let mut new_allocations = Vec::with_capacity(owned_pairs.len() * 2);
    let memory = mem();
    for (index, (key_bytes, value_bytes)) in owned_pairs.iter().enumerate() {
        let guest_key = key_bytes.as_ref().map_or(0, |bytes| heap().strdup(bytes));
        let guest_value = value_bytes.as_ref().map_or(0, |bytes| heap().strdup(bytes));
        if guest_key != 0 {
            new_allocations.push(guest_key);
        }
        if guest_value != 0 {
            new_allocations.push(guest_value);
        }
        let slot = pairs_address + index as u32 * 8;
        memory.write_u32(slot, guest_key);
        memory.write_u32(slot + 4, guest_value);
    }
    let mut old_allocations = std::mem::replace(
        &mut entry
            .buffers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .key_status_allocations,
        new_allocations,
    );
    free_list(&mut old_allocations);
    AMEDIA_OK
}

pub(super) fn get_provision_request(handle: u32, request_out: u32, size_out: u32, url_out: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if !mapped_range(request_out, 4) || !mapped_range(size_out, 4) || !mapped_range(url_out, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_getProvisionRequest") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *mut *const u8, *mut usize, *mut *const c_char) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_request, owned_url) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None, None);
        }
        let mut request: *const u8 = std::ptr::null();
        let mut size: usize = 0;
        let mut url: *const c_char = std::ptr::null();
        let status = call(entry_for_call.host as *mut c_void, &mut request, &mut size, &mut url);
        if status != AMEDIA_OK {
            return (status, None, None);
        }
        (
            AMEDIA_OK,
            copy_host_bytes_owned(request, size),
            copy_host_text_owned(url),
        )
    });
    if status != AMEDIA_OK {
        return status;
    }
    let (guest_request, request_length) = match owned_request {
        None => (0, 0),
        Some(bytes) => {
            let Some(allocated) = copy_owned_bytes(&bytes) else {
                return AMEDIA_ERROR_UNKNOWN;
            };
            (allocated, bytes.len())
        }
    };
    let guest_url = owned_url.as_ref().map_or(0, |bytes| heap().strdup(bytes));
    let (old_request, old_url) = {
        let mut buffers = entry.buffers.lock().unwrap_or_else(|poison| poison.into_inner());
        (
            buffers.provision_request_guest.replace(guest_request),
            buffers.provision_url_guest.replace(guest_url),
        )
    };
    if let Some(previous) = old_request {
        if previous != 0 {
            heap().free(previous);
        }
    }
    if let Some(previous) = old_url {
        if previous != 0 {
            heap().free(previous);
        }
    }
    let memory = mem();
    memory.write_u32(request_out, guest_request);
    memory.write_u32(size_out, request_length as u32);
    memory.write_u32(url_out, guest_url);
    AMEDIA_OK
}

pub(super) fn get_secure_stops(handle: u32, stops_address: u32, count_address: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if !mapped_range(count_address, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let capacity = mem().read_u32(count_address) as usize;
    if capacity > 0 {
        let Some(table_bytes) = (capacity as u64).checked_mul(8) else {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        };
        if !mapped_range(stops_address, table_bytes) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_getSecureStops") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *mut HostByteArray, *mut usize) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_stops, returned_count) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, Vec::new(), 0);
        }
        let mut stops = vec![HostByteArray::default(); capacity];
        let mut count = capacity;
        let out_pointer = if capacity == 0 {
            std::ptr::null_mut()
        } else {
            stops.as_mut_ptr()
        };
        let status = call(entry_for_call.host as *mut c_void, out_pointer, &mut count);
        if status != AMEDIA_OK {
            return (status, Vec::new(), count);
        }
        let written = count.min(capacity);
        let copied = stops
            .iter()
            .take(written)
            .map(|stop| copy_host_bytes_owned(stop.pointer, stop.length))
            .collect();
        (AMEDIA_OK, copied, count)
    });
    if status == AMEDIA_ERROR_INVALID_OBJECT {
        return status;
    }
    mem().write_u32(count_address, returned_count as u32);
    if status != AMEDIA_OK {
        return status;
    }
    let mut new_allocations = Vec::with_capacity(owned_stops.len());
    let memory = mem();
    for (index, stop_bytes) in owned_stops.iter().enumerate() {
        let (guest_bytes, length) = match stop_bytes {
            None => (0, 0),
            Some(bytes) => (copy_owned_bytes(bytes).unwrap_or(0), bytes.len()),
        };
        if guest_bytes != 0 {
            new_allocations.push(guest_bytes);
        }
        let slot = stops_address + index as u32 * 8;
        memory.write_u32(slot, guest_bytes);
        memory.write_u32(slot + 4, length as u32);
    }
    let mut old_allocations = std::mem::replace(
        &mut entry
            .buffers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .secure_stops_allocations,
        new_allocations,
    );
    free_list(&mut old_allocations);
    AMEDIA_OK
}

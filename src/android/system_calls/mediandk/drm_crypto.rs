//! Android `AMediaDrm` property getters and session cipher/signature helpers.
//!
//! Used by `super::drm`. Uses `super::{drm, host}` and `crate::engine::runtime`.
//!
//! Copies NDK-owned property strings and byte arrays into owned Rust buffers under the DRM entry's
//! operation lock before publishing into guest memory, and validates guest buffers for
//! `AMediaDrm_encrypt`, `AMediaDrm_decrypt`, `AMediaDrm_sign`, and `AMediaDrm_verify`.
//!
//! Main parts, in order: `get_property_string`, `get_property_byte_array`, `cipher_operation`,
//! `sign_message`, and `verify_message`.

use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::drm::{lookup_drm, read_guest_byte_array, HostByteArray};
use super::host::{
    copy_bytes_to_guest, mapped_range, read_guest_text, resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNKNOWN, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil};

pub(super) fn get_property_string(handle: u32, name_address: u32, value_out: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(property_name) = read_guest_text(name_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if !mapped_range(value_out, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_getPropertyString") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *const c_char, *mut *const c_char) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_text) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None);
        }
        let mut value: *const c_char = std::ptr::null();
        let status = call(entry_for_call.host as *mut c_void, property_name.as_ptr(), &mut value);
        if status != AMEDIA_OK {
            return (status, None);
        }
        let copied = (!value.is_null()).then(|| unsafe { CStr::from_ptr(value) }.to_bytes().to_vec());
        (AMEDIA_OK, copied)
    });
    if status != AMEDIA_OK {
        return status;
    }
    let guest_copy = owned_text.as_ref().map_or(0, |bytes| heap().strdup(bytes));
    let old = entry
        .buffers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .property_string_guest
        .replace(guest_copy);
    if let Some(previous) = old {
        if previous != 0 {
            heap().free(previous);
        }
    }
    mem().write_u32(value_out, guest_copy);
    AMEDIA_OK
}

pub(super) fn get_property_byte_array(handle: u32, name_address: u32, value_out: u32) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(property_name) = read_guest_text(name_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if !mapped_range(value_out, 8) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_getPropertyByteArray") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void, *const c_char, *mut HostByteArray) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    let (status, owned_bytes) = without_gil(move || {
        let _serial = entry_for_call
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, None);
        }
        let mut value = HostByteArray::default();
        let status = call(entry_for_call.host as *mut c_void, property_name.as_ptr(), &mut value);
        if status != AMEDIA_OK {
            return (status, None);
        }
        let copied = if value.pointer.is_null() {
            None
        } else if value.length == 0 {
            Some(Vec::new())
        } else {
            Some(unsafe { std::slice::from_raw_parts(value.pointer, value.length) }.to_vec())
        };
        (AMEDIA_OK, copied)
    });
    if status != AMEDIA_OK {
        return status;
    }
    let (guest_bytes, length) = match owned_bytes {
        None => (0, 0),
        Some(bytes) => {
            let Some(allocated) = copy_bytes_to_guest(bytes.as_ptr(), bytes.len()) else {
                return AMEDIA_ERROR_UNKNOWN;
            };
            (allocated, bytes.len())
        }
    };
    let old = entry
        .buffers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .property_bytes_guest
        .replace(guest_bytes);
    if let Some(previous) = old {
        if previous != 0 {
            heap().free(previous);
        }
    }
    let memory = mem();
    memory.write_u32(value_out, guest_bytes);
    memory.write_u32(value_out + 4, length as u32);
    AMEDIA_OK
}

#[allow(clippy::too_many_arguments)]
pub(super) fn cipher_operation(
    symbol_name: &str,
    handle: u32,
    session_address: u32,
    algorithm_address: u32,
    key_id_address: u32,
    iv_address: u32,
    input_address: u32,
    output_address: u32,
    data_size: u32,
) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let (Some(session), Some(algorithm)) = (
        read_guest_byte_array(session_address),
        read_guest_text(algorithm_address),
    ) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if (key_id_address != 0 && !mapped_range(key_id_address, 16))
        || (iv_address != 0 && !mapped_range(iv_address, 16))
        || (data_size > 0
            && (!mapped_range(input_address, u64::from(data_size))
                || !mapped_range(output_address, u64::from(data_size))))
    {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol(symbol_name) else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let memory = mem();
    let (session_pointer, session_length) = (session.pointer as usize, session.length);
    let host_key_id = memory.host_or_null(key_id_address) as usize;
    let host_iv = memory.host_or_null(iv_address) as usize;
    let host_input = memory.host_or_null(input_address) as usize;
    let host_output = memory.host_or_null(output_address) as usize;
    type CipherCall = extern "C" fn(
        *mut c_void,
        *const HostByteArray,
        *const c_char,
        *mut u8,
        *mut u8,
        *const u8,
        *mut u8,
        usize,
    ) -> i32;
    let call: CipherCall = unsafe { std::mem::transmute(symbol) };
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_OBJECT;
        }
        let host_session = HostByteArray {
            pointer: session_pointer as *const u8,
            length: session_length,
        };
        call(
            entry.host as *mut c_void,
            &host_session,
            algorithm.as_ptr(),
            host_key_id as *mut u8,
            host_iv as *mut u8,
            host_input as *const u8,
            host_output as *mut u8,
            data_size as usize,
        )
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sign_message(
    handle: u32,
    session_address: u32,
    algorithm_address: u32,
    key_id_address: u32,
    message_address: u32,
    message_size: u32,
    signature_address: u32,
    signature_size_address: u32,
) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let (Some(session), Some(algorithm)) = (
        read_guest_byte_array(session_address),
        read_guest_text(algorithm_address),
    ) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if !mapped_range(signature_size_address, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let signature_capacity = mem().read_u32(signature_size_address);
    if (key_id_address != 0 && !mapped_range(key_id_address, 16))
        || (message_size > 0 && !mapped_range(message_address, u64::from(message_size)))
        || (signature_capacity > 0 && !mapped_range(signature_address, u64::from(signature_capacity)))
    {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_sign") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let memory = mem();
    let (session_pointer, session_length) = (session.pointer as usize, session.length);
    let host_key_id = memory.host_or_null(key_id_address) as usize;
    let host_message = memory.host_or_null(message_address) as usize;
    let host_signature = memory.host_or_null(signature_address) as usize;
    type SignCall = extern "C" fn(
        *mut c_void,
        *const HostByteArray,
        *const c_char,
        *mut u8,
        *mut u8,
        usize,
        *mut u8,
        *mut usize,
    ) -> i32;
    let call: SignCall = unsafe { std::mem::transmute(symbol) };
    let (status, returned_size) = without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, 0);
        }
        let host_session = HostByteArray {
            pointer: session_pointer as *const u8,
            length: session_length,
        };
        let mut size = signature_capacity as usize;
        let status = call(
            entry.host as *mut c_void,
            &host_session,
            algorithm.as_ptr(),
            host_key_id as *mut u8,
            host_message as *mut u8,
            message_size as usize,
            host_signature as *mut u8,
            &mut size,
        );
        (status, size)
    });
    if status != AMEDIA_ERROR_INVALID_OBJECT {
        mem().write_u32(signature_size_address, returned_size as u32);
    }
    status
}

#[allow(clippy::too_many_arguments)]
pub(super) fn verify_message(
    handle: u32,
    session_address: u32,
    algorithm_address: u32,
    key_id_address: u32,
    message_address: u32,
    message_size: u32,
    signature_address: u32,
    signature_size: u32,
) -> i32 {
    let Some(entry) = lookup_drm(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let (Some(session), Some(algorithm)) = (
        read_guest_byte_array(session_address),
        read_guest_text(algorithm_address),
    ) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if (key_id_address != 0 && !mapped_range(key_id_address, 16))
        || (message_size > 0 && !mapped_range(message_address, u64::from(message_size)))
        || (signature_size > 0 && !mapped_range(signature_address, u64::from(signature_size)))
    {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaDrm_verify") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let memory = mem();
    let (session_pointer, session_length) = (session.pointer as usize, session.length);
    let host_key_id = memory.host_or_null(key_id_address) as usize;
    let host_message = memory.host_or_null(message_address) as usize;
    let host_signature = memory.host_or_null(signature_address) as usize;
    type VerifyCall = extern "C" fn(
        *mut c_void,
        *const HostByteArray,
        *const c_char,
        *mut u8,
        *const u8,
        usize,
        *const u8,
        usize,
    ) -> i32;
    let call: VerifyCall = unsafe { std::mem::transmute(symbol) };
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_OBJECT;
        }
        let host_session = HostByteArray {
            pointer: session_pointer as *const u8,
            length: session_length,
        };
        call(
            entry.host as *mut c_void,
            &host_session,
            algorithm.as_ptr(),
            host_key_id as *mut u8,
            host_message as *const u8,
            message_size as usize,
            host_signature as *const u8,
            signature_size as usize,
        )
    })
}

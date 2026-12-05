//! Android `AMediaCrypto`, `AMediaCodecCryptoInfo`, and `AMediaCodecActionCode` bridges (15 funcs).
//!
//! Used by `super::handler`, `super::codec` (for `configure` and `queueSecureInputBuffer`), and
//! `super::extractor` (for `getSampleCryptoInfo`). Uses `super::host` and `crate::engine::runtime`.
//!
//! Translates 32-bit `size_t` subsample arrays (`clearbytes`, `encryptedbytes`) to and from 64-bit
//! `usize` arrays and wraps host `AMediaCrypto*` and `AMediaCodecCryptoInfo*` pointers in opaque
//! 32-bit handles.
//!
//! Main parts, in order: `CryptoInfoPattern` layout, handle tables with cross-module helpers,
//! `handler` dispatch, and private subsample-array conversion helpers.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

use super::host::{
    mapped_range, next_handle, read_guest_text, resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

/// Matches `<media/NdkMediaCodec.h>` `cryptoinfo_pattern_t` (8 bytes on ARM32 and ARM64).
#[repr(C)]
struct CryptoInfoPattern {
    encrypt_blocks: i32,
    skip_blocks: i32,
}

fn cryptos() -> &'static Mutex<HashMap<u32, usize>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn crypto_infos() -> &'static Mutex<HashMap<u32, usize>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn lookup_crypto(handle: u32) -> Option<*mut c_void> {
    cryptos()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .map(|&host| host as *mut c_void)
}

pub(super) fn wrap_crypto_info(host: *mut c_void) -> u32 {
    if host.is_null() {
        return 0;
    }
    let handle = next_handle();
    crypto_infos()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(handle, host as usize);
    handle
}

pub(super) fn lookup_crypto_info(handle: u32) -> Option<*mut c_void> {
    crypto_infos()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .map(|&host| host as *mut c_void)
}

/// Computes the sum of clear and encrypted byte counts across all subsamples of `host_info`.
pub(super) fn subsample_total_bytes(host_info: *mut c_void) -> Option<usize> {
    let count = query_subsample_count(host_info)?;
    if count == 0 {
        return Some(0);
    }
    let clear_symbol = resolve_symbol("AMediaCodecCryptoInfo_getClearBytes")?;
    let encrypted_symbol = resolve_symbol("AMediaCodecCryptoInfo_getEncryptedBytes")?;
    let get_clear: extern "C" fn(*mut c_void, *mut usize) -> i32 = unsafe { std::mem::transmute(clear_symbol) };
    let get_encrypted: extern "C" fn(*mut c_void, *mut usize) -> i32 = unsafe { std::mem::transmute(encrypted_symbol) };
    let mut clear_bytes = vec![0usize; count];
    let mut encrypted_bytes = vec![0usize; count];
    if get_clear(host_info, clear_bytes.as_mut_ptr()) != AMEDIA_OK {
        return None;
    }
    if get_encrypted(host_info, encrypted_bytes.as_mut_ptr()) != AMEDIA_OK {
        return None;
    }
    let mut total = 0usize;
    for index in 0..count {
        total = total
            .checked_add(clear_bytes[index])?
            .checked_add(encrypted_bytes[index])?;
    }
    Some(total)
}

/// Dispatches all 15 `AMediaCrypto_*`, `AMediaCodecCryptoInfo_*`, and `AMediaCodecActionCode_*` calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaCodecActionCode_isRecoverable" | "AMediaCodecActionCode_isTransient" => handler!(|uc, args| {
            let action_code = args.i32();
            let call_name = uc.get_data().current_call;
            let Some(symbol) = resolve_symbol(call_name) else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(i32) -> bool = unsafe { std::mem::transmute(symbol) };
            Ret::U32(u32::from(call(action_code)))
        }),
        "AMediaCrypto_isCryptoSchemeSupported" => handler!(|uc, args| {
            let uuid_address = args.u32();
            if !mapped_range(uuid_address, 16) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaCrypto_isCryptoSchemeSupported") else {
                return Ret::U32(0);
            };
            let mut uuid = [0u8; 16];
            uuid.copy_from_slice(mem().bytes(uuid_address, 16));
            let call: extern "C" fn(*const u8) -> bool = unsafe { std::mem::transmute(symbol) };
            Ret::U32(u32::from(without_gil(move || call(uuid.as_ptr()))))
        }),
        "AMediaCrypto_requiresSecureDecoderComponent" => handler!(|uc, args| {
            let Some(mime) = read_guest_text(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaCrypto_requiresSecureDecoderComponent") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*const c_char) -> bool = unsafe { std::mem::transmute(symbol) };
            Ret::U32(u32::from(without_gil(move || call(mime.as_ptr()))))
        }),
        "AMediaCrypto_new" => handler!(|uc, args| {
            let (uuid_address, init_data, init_size) = (args.u32(), args.u32(), args.u32());
            if !mapped_range(uuid_address, 16) || (init_size > 0 && !mapped_range(init_data, u64::from(init_size))) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaCrypto_new") else {
                return Ret::U32(0);
            };
            let mut uuid = [0u8; 16];
            uuid.copy_from_slice(mem().bytes(uuid_address, 16));
            let host_init = mem().host_or_null(init_data) as usize;
            let call: extern "C" fn(*const u8, *const c_void, usize) -> *mut c_void =
                unsafe { std::mem::transmute(symbol) };
            let created = without_gil(move || call(uuid.as_ptr(), host_init as *const c_void, init_size as usize));
            if created.is_null() {
                return Ret::U32(0);
            }
            let handle = next_handle();
            cryptos()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(handle, created as usize);
            Ret::U32(handle)
        }),
        "AMediaCrypto_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::Void;
            }
            let removed = cryptos()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            if let (Some(host_crypto), Some(symbol)) = (removed, resolve_symbol("AMediaCrypto_delete")) {
                let call: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(symbol) };
                without_gil(move || call(host_crypto as *mut c_void));
            }
            Ret::Void
        }),
        "AMediaCodecCryptoInfo_new" => handler!(|uc, args| {
            let (subsample_count, key_address, iv_address, mode, clear_address, encrypted_address) =
                (args.i32(), args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            Ret::U32(create_crypto_info(
                subsample_count,
                key_address,
                iv_address,
                mode,
                clear_address,
                encrypted_address,
            ))
        }),
        "AMediaCodecCryptoInfo_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::U32(AMEDIA_OK as u32);
            }
            let removed = crypto_infos()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(host_info) = removed else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaCodecCryptoInfo_delete") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(call(host_info as *mut c_void) as u32)
        }),
        "AMediaCodecCryptoInfo_setPattern" => handler!(|uc, args| {
            let (handle, pattern_address) = (args.u32(), args.u32());
            let Some(host_info) = lookup_crypto_info(handle) else {
                return Ret::Void;
            };
            if pattern_address != 0 && !mapped_range(pattern_address, 8) {
                return Ret::Void;
            }
            let Some(symbol) = resolve_symbol("AMediaCodecCryptoInfo_setPattern") else {
                return Ret::Void;
            };
            let call: extern "C" fn(*mut c_void, *mut CryptoInfoPattern) = unsafe { std::mem::transmute(symbol) };
            if pattern_address == 0 {
                call(host_info, std::ptr::null_mut());
            } else {
                let memory = mem();
                let mut pattern = CryptoInfoPattern {
                    encrypt_blocks: memory.read_u32(pattern_address) as i32,
                    skip_blocks: memory.read_u32(pattern_address + 4) as i32,
                };
                call(host_info, &mut pattern);
            }
            Ret::Void
        }),
        "AMediaCodecCryptoInfo_getNumSubSamples" => handler!(|uc, args| {
            let Some(host_info) = lookup_crypto_info(args.u32()) else {
                return Ret::U32(0);
            };
            Ret::U32(query_subsample_count(host_info).unwrap_or(0) as u32)
        }),
        "AMediaCodecCryptoInfo_getKey" | "AMediaCodecCryptoInfo_getIV" => handler!(|uc, args| {
            let (handle, destination) = (args.u32(), args.u32());
            let Some(host_info) = lookup_crypto_info(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            if !mapped_range(destination, 16) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void, *mut u8) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut bytes = [0u8; 16];
            let status = call(host_info, bytes.as_mut_ptr());
            if status == AMEDIA_OK {
                mem().write_bytes(destination, &bytes);
            }
            Ret::U32(status as u32)
        }),
        "AMediaCodecCryptoInfo_getMode" => handler!(|uc, args| {
            let Some(host_info) = lookup_crypto_info(args.u32()) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaCodecCryptoInfo_getMode") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(call(host_info) as u32)
        }),
        "AMediaCodecCryptoInfo_getClearBytes" | "AMediaCodecCryptoInfo_getEncryptedBytes" => handler!(|uc, args| {
            let (handle, destination) = (args.u32(), args.u32());
            Ret::U32(copy_subsample_sizes(handle, destination, uc.get_data().current_call) as u32)
        }),
        _ => None,
    }
}

fn query_subsample_count(host_info: *mut c_void) -> Option<usize> {
    let symbol = resolve_symbol("AMediaCodecCryptoInfo_getNumSubSamples")?;
    let call: extern "C" fn(*mut c_void) -> usize = unsafe { std::mem::transmute(symbol) };
    Some(call(host_info))
}

fn read_guest_size_array(address: u32, count: usize) -> Option<Option<Vec<usize>>> {
    if address == 0 {
        return Some(None);
    }
    let byte_count = (count as u64).checked_mul(4)?;
    if byte_count > 0 && !mapped_range(address, byte_count) {
        return None;
    }
    let memory = mem();
    let mut values = Vec::with_capacity(count);
    for index in 0..count {
        values.push(memory.read_u32(address + index as u32 * 4) as usize);
    }
    Some(Some(values))
}

fn create_crypto_info(
    subsample_count: i32,
    key_address: u32,
    initialization_vector_address: u32,
    mode: i32,
    clear_address: u32,
    encrypted_address: u32,
) -> u32 {
    if subsample_count < 0 {
        return 0;
    }
    if key_address != 0 && !mapped_range(key_address, 16) {
        return 0;
    }
    if initialization_vector_address != 0 && !mapped_range(initialization_vector_address, 16) {
        return 0;
    }
    let count = subsample_count as usize;
    let (Some(clear_bytes), Some(encrypted_bytes)) = (
        read_guest_size_array(clear_address, count),
        read_guest_size_array(encrypted_address, count),
    ) else {
        return 0;
    };
    let Some(symbol) = resolve_symbol("AMediaCodecCryptoInfo_new") else {
        return 0;
    };
    let mut key_copy = [0u8; 16];
    let mut iv_copy = [0u8; 16];
    let key_pointer = if key_address == 0 {
        std::ptr::null_mut()
    } else {
        key_copy.copy_from_slice(mem().bytes(key_address, 16));
        key_copy.as_mut_ptr()
    };
    let iv_pointer = if initialization_vector_address == 0 {
        std::ptr::null_mut()
    } else {
        iv_copy.copy_from_slice(mem().bytes(initialization_vector_address, 16));
        iv_copy.as_mut_ptr()
    };
    let mut clear_copy = clear_bytes;
    let mut encrypted_copy = encrypted_bytes;
    let clear_pointer = clear_copy
        .as_mut()
        .map_or(std::ptr::null_mut(), |values| values.as_mut_ptr());
    let encrypted_pointer = encrypted_copy
        .as_mut()
        .map_or(std::ptr::null_mut(), |values| values.as_mut_ptr());
    type NewCryptoInfo = extern "C" fn(i32, *mut u8, *mut u8, i32, *mut usize, *mut usize) -> *mut c_void;
    let call: NewCryptoInfo = unsafe { std::mem::transmute(symbol) };
    wrap_crypto_info(call(
        subsample_count,
        key_pointer,
        iv_pointer,
        mode,
        clear_pointer,
        encrypted_pointer,
    ))
}

fn copy_subsample_sizes(handle: u32, destination: u32, symbol_name: &str) -> i32 {
    let Some(host_info) = lookup_crypto_info(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(count) = query_subsample_count(host_info) else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let Some(byte_count) = (count as u64).checked_mul(4) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if destination == 0 || (byte_count > 0 && !mapped_range(destination, byte_count)) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol(symbol_name) else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let call: extern "C" fn(*mut c_void, *mut usize) -> i32 = unsafe { std::mem::transmute(symbol) };
    let mut host_values = vec![0usize; count];
    let status = call(host_info, host_values.as_mut_ptr());
    if status == AMEDIA_OK {
        let memory = mem();
        for (index, &value) in host_values.iter().enumerate() {
            memory.write_u32(destination + index as u32 * 4, value as u32);
        }
    }
    status
}

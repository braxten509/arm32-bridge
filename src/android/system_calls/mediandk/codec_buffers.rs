//! Android `AMediaCodec` input/output buffer mirrors, queueing, and component name helpers.
//!
//! Used by `super::codec`. Uses `super::{codec, codec_crypto, host}` and `crate::engine::runtime`.
//!
//! Mirrors 64-bit host codec buffers into reusable 32-bit guest heap blocks, invalidates cached
//! host pointers on queue/flush/stop so stale pointers are never written, respects
//! `AMediaCodecBufferInfo` spans for output copies, widens ARM32 `_off_t_compat` offsets to ARM64
//! `off_t`, and copies codec names into guest memory.
//!
//! Main parts, in order: `get_codec_buffer`, `queue_input_buffer`, `queue_secure_input_buffer`,
//! `get_codec_name`, and `sync_input_mirror_to_host`.

use std::ffi::{c_char, c_void};
use std::sync::atomic::Ordering;

use super::codec::{lookup_codec_entry, BufferMirror, CodecEntry};
use super::codec_crypto::{lookup_crypto_info, subsample_total_bytes};
use super::host::{
    copy_host_text_to_guest, mapped_range, resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT, AMEDIA_ERROR_INVALID_PARAMETER,
    AMEDIA_ERROR_UNKNOWN, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil};

/// Acquires or refreshes a reusable guest mirror for codec input or output buffer `index`.
pub(super) fn get_codec_buffer(handle: u32, index: usize, out_size_address: u32, is_input: bool) -> u32 {
    if out_size_address != 0 && !mapped_range(out_size_address, 4) {
        return 0;
    }
    let Some(entry) = lookup_codec_entry(handle) else {
        return 0;
    };
    let symbol_name = if is_input {
        "AMediaCodec_getInputBuffer"
    } else {
        "AMediaCodec_getOutputBuffer"
    };
    let Some(symbol) = resolve_symbol(symbol_name) else {
        return 0;
    };
    let call: extern "C" fn(*mut c_void, usize, *mut usize) -> *mut u8 = unsafe { std::mem::transmute(symbol) };
    let mut host_size: usize = 0;
    let host_pointer = call(entry.host as *mut c_void, index, &mut host_size);
    if out_size_address != 0 {
        let clamped_size = u32::try_from(host_size).unwrap_or(u32::MAX);
        mem().write_u32(out_size_address, clamped_size);
    }
    if host_pointer.is_null() {
        return 0;
    }
    let mut buffers = entry.buffers.lock().unwrap_or_else(|poison| poison.into_inner());
    if entry.closing.load(Ordering::Acquire) {
        return 0;
    }
    // Through API 35, getOutputBuffer's out_size may be inaccurate; prefer dequeue/async BufferInfo span.
    let output_span = (!is_input)
        .then(|| buffers.last_output_info.get(&index).copied())
        .flatten()
        .and_then(|(offset, size)| {
            (offset >= 0 && size >= 0)
                .then(|| (offset as usize).checked_add(size as usize))
                .flatten()
                .map(|end| (offset as usize, size as usize, end))
        });
    let required_bytes = if let Some((_, _, end)) = output_span {
        end.max(1)
    } else {
        host_size.max(1)
    };
    let Ok(needed) = u32::try_from(required_bytes) else {
        return 0;
    };
    let map = if is_input {
        &mut buffers.input_buffers
    } else {
        &mut buffers.output_buffers
    };
    let (guest_pointer, guest_capacity) = match map.get(&index).copied() {
        Some(mirror) if mirror.guest_pointer != 0 && mirror.guest_capacity >= needed => {
            (mirror.guest_pointer, mirror.guest_capacity)
        }
        Some(mirror) if mirror.guest_pointer != 0 => {
            let grown = heap().realloc(mirror.guest_pointer, needed);
            if grown == 0 {
                return 0;
            }
            (grown, needed)
        }
        _ => {
            let allocated = heap().malloc(needed);
            if allocated == 0 {
                return 0;
            }
            (allocated, needed)
        }
    };
    if !is_input {
        match output_span {
            Some((offset, size, _)) if size > 0 => {
                if let Some(guest_start) = guest_pointer.checked_add(offset as u32) {
                    unsafe {
                        std::ptr::copy_nonoverlapping(host_pointer.add(offset), mem().host(guest_start), size);
                    }
                }
            }
            None if host_size > 0 => unsafe {
                std::ptr::copy_nonoverlapping(host_pointer, mem().host(guest_pointer), host_size);
            },
            _ => {}
        }
    }
    map.insert(
        index,
        BufferMirror {
            active_host: Some((host_pointer as usize, host_size)),
            guest_pointer,
            guest_capacity,
        },
    );
    guest_pointer
}

/// Syncs guest input bytes to the host codec buffer and invokes `AMediaCodec_queueInputBuffer`.
pub(super) fn queue_input_buffer(handle: u32, index: usize, offset: i32, size: usize, time_us: u64, flags: u32) -> i32 {
    let Some(entry) = lookup_codec_entry(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if let Err(status) = sync_input_mirror_to_host(&entry, index, offset, size) {
        return status;
    }
    let Some(symbol) = resolve_symbol("AMediaCodec_queueInputBuffer") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let host_codec = entry.host;
    type QueueCall = extern "C" fn(*mut c_void, usize, libc::off_t, usize, u64, u32) -> i32;
    let call: QueueCall = unsafe { std::mem::transmute(symbol) };
    let status = without_gil(move || {
        call(
            host_codec as *mut c_void,
            index,
            libc::off_t::from(offset),
            size,
            time_us,
            flags,
        )
    });
    if status == AMEDIA_OK {
        invalidate_input_host(&entry, index);
    }
    status
}

/// Syncs encrypted guest input bytes to the host buffer and calls `AMediaCodec_queueSecureInputBuffer`.
pub(super) fn queue_secure_input_buffer(
    handle: u32,
    index: usize,
    offset: i32,
    crypto_info_handle: u32,
    time_us: u64,
    flags: u32,
) -> i32 {
    let Some(entry) = lookup_codec_entry(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let host_crypto_info = if crypto_info_handle == 0 {
        std::ptr::null_mut()
    } else {
        match lookup_crypto_info(crypto_info_handle) {
            Some(pointer) => pointer,
            None => return AMEDIA_ERROR_INVALID_PARAMETER,
        }
    };
    if !host_crypto_info.is_null() {
        let total = subsample_total_bytes(host_crypto_info).unwrap_or(0);
        if let Err(status) = sync_input_mirror_to_host(&entry, index, offset, total) {
            return status;
        }
    }
    let Some(symbol) = resolve_symbol("AMediaCodec_queueSecureInputBuffer") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let host_codec = entry.host;
    let crypto_address = host_crypto_info as usize;
    type QueueSecureCall = extern "C" fn(*mut c_void, usize, libc::off_t, *mut c_void, u64, u32) -> i32;
    let call: QueueSecureCall = unsafe { std::mem::transmute(symbol) };
    let status = without_gil(move || {
        call(
            host_codec as *mut c_void,
            index,
            libc::off_t::from(offset),
            crypto_address as *mut c_void,
            time_us,
            flags,
        )
    });
    if status == AMEDIA_OK {
        invalidate_input_host(&entry, index);
    }
    status
}

/// Queries the component name, copies it to guest memory, and releases the host allocation.
pub(super) fn get_codec_name(handle: u32, out_name: u32) -> i32 {
    let Some(entry) = lookup_codec_entry(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if !mapped_range(out_name, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaCodec_getName") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let call: extern "C" fn(*mut c_void, *mut *mut c_char) -> i32 = unsafe { std::mem::transmute(symbol) };
    let mut host_name: *mut c_char = std::ptr::null_mut();
    let status = call(entry.host as *mut c_void, &mut host_name);
    if status != AMEDIA_OK {
        return status;
    }
    let guest_copy = copy_host_text_to_guest(host_name);
    if !host_name.is_null() {
        if let Some(release_symbol) = resolve_symbol("AMediaCodec_releaseName") {
            let release: extern "C" fn(*mut c_void, *mut c_char) = unsafe { std::mem::transmute(release_symbol) };
            release(entry.host as *mut c_void, host_name);
        }
    }
    if guest_copy == 0 && !host_name.is_null() {
        return AMEDIA_ERROR_UNKNOWN;
    }
    if guest_copy != 0 {
        entry
            .buffers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .allocated_names
            .insert(guest_copy);
    }
    mem().write_u32(out_name, guest_copy);
    AMEDIA_OK
}

fn invalidate_input_host(entry: &CodecEntry, index: usize) {
    if let Some(mirror) = entry
        .buffers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .input_buffers
        .get_mut(&index)
    {
        mirror.active_host = None;
    }
}

fn sync_input_mirror_to_host(entry: &CodecEntry, index: usize, offset: i32, byte_count: usize) -> Result<(), i32> {
    if offset < 0 {
        return Err(AMEDIA_ERROR_INVALID_PARAMETER);
    }
    if byte_count == 0 {
        return Ok(());
    }
    let buffers = entry.buffers.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(mirror) = buffers.input_buffers.get(&index) else {
        return Ok(());
    };
    let Some((host_pointer, host_size)) = mirror.active_host else {
        // Never copy into a previously queued, flushed, or stopped host allocation.
        return Ok(());
    };
    let start = offset as usize;
    let Some(end) = start.checked_add(byte_count) else {
        return Err(AMEDIA_ERROR_INVALID_PARAMETER);
    };
    if end > host_size || end > mirror.guest_capacity as usize {
        return Err(AMEDIA_ERROR_INVALID_PARAMETER);
    }
    let Some(guest_start) = mirror.guest_pointer.checked_add(offset as u32) else {
        return Err(AMEDIA_ERROR_INVALID_PARAMETER);
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            mem().host(guest_start),
            (host_pointer as *mut u8).add(start),
            byte_count,
        );
    }
    Ok(())
}

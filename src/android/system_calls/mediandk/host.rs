//! Shared host `libmediandk.so` loader, error constants, handle counter, and guest memory helpers.
//!
//! Used by all `mediandk` Android submodules (`format`, `codec`, `codec_async`, `codec_crypto`,
//! `extractor`, `muxer`, `drm`, `image_reader`) and `mediandk::mod`. Uses `crate::engine::{memory,
//! runtime}` and lazily opens `libmediandk.so`.
//!
//! Main parts, in order: NDK status constants, `MediaCodecBufferInfo`, monotonic handle allocator,
//! lazy `dlopen`/`dlsym` resolver, and guest memory/string marshaling helpers.

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::engine::memory::layout;
use crate::engine::runtime::{heap, mem};

pub(super) const AMEDIA_OK: i32 = 0;
pub(super) const AMEDIA_ERROR_UNKNOWN: i32 = -10000;
pub(super) const AMEDIA_ERROR_UNSUPPORTED: i32 = -10002;
pub(super) const AMEDIA_ERROR_INVALID_OBJECT: i32 = -10003;
pub(super) const AMEDIA_ERROR_INVALID_PARAMETER: i32 = -10004;

const HANDLE_BASE: u32 = 0xDD00_0004;
const MAX_TEXT_SCAN: usize = 1024 * 1024;

/// Matches `<media/NdkMediaCodec.h>` `AMediaCodecBufferInfo` (24 bytes on ARM32 and ARM64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct MediaCodecBufferInfo {
    pub(super) offset: i32,
    pub(super) size: i32,
    pub(super) presentation_time_us: i64,
    pub(super) flags: u32,
}

static NEXT_HANDLE: AtomicU32 = AtomicU32::new(HANDLE_BASE);

pub(super) fn next_handle() -> u32 {
    NEXT_HANDLE.fetch_add(4, Ordering::Relaxed)
}

fn library_handle() -> usize {
    static LIBRARY: OnceLock<usize> = OnceLock::new();
    *LIBRARY.get_or_init(|| unsafe { libc::dlopen(c"libmediandk.so".as_ptr(), libc::RTLD_NOW) as usize })
}

pub(super) fn resolve_symbol(name: &str) -> Option<usize> {
    let handle = library_handle();
    if handle == 0 {
        return None;
    }
    let symbol = CString::new(name).ok()?;
    let address = unsafe { libc::dlsym(handle as *mut c_void, symbol.as_ptr()) as usize };
    (address != 0).then_some(address)
}

pub(super) fn mapped_range(address: u32, byte_count: u64) -> bool {
    if address == 0 {
        return false;
    }
    let Some(end) = u64::from(address).checked_add(byte_count) else {
        return false;
    };
    layout().mapped(address, end)
}

/// Reads a NUL-terminated guest string if every byte through the terminator is mapped.
pub(super) fn read_guest_text(address: u32) -> Option<CString> {
    if address == 0 {
        return None;
    }
    let memory = mem();
    let mut bytes = Vec::new();
    for offset in 0..MAX_TEXT_SCAN {
        let current = address.checked_add(offset as u32)?;
        if !mapped_range(current, 1) {
            return None;
        }
        let byte = memory.read_u8(current);
        if byte == 0 {
            return CString::new(bytes).ok();
        }
        bytes.push(byte);
    }
    None
}

/// Reads an optional guest C string: `0` yields `Some(None)`, invalid non-zero yields `None`.
pub(super) fn read_optional_guest_text(address: u32) -> Option<Option<CString>> {
    if address == 0 {
        Some(None)
    } else {
        read_guest_text(address).map(Some)
    }
}

pub(super) fn read_buffer_info(address: u32) -> Option<MediaCodecBufferInfo> {
    if !mapped_range(address, 24) {
        return None;
    }
    let memory = mem();
    Some(MediaCodecBufferInfo {
        offset: memory.read_u32(address) as i32,
        size: memory.read_u32(address + 4) as i32,
        presentation_time_us: memory.read_u64(address + 8) as i64,
        flags: memory.read_u32(address + 16),
    })
}

pub(super) fn write_buffer_info(address: u32, info: &MediaCodecBufferInfo) {
    let memory = mem();
    memory.write_u32(address, info.offset as u32);
    memory.write_u32(address + 4, info.size as u32);
    memory.write_u64(address + 8, info.presentation_time_us as u64);
    memory.write_u32(address + 16, info.flags);
    memory.write_u32(address + 20, 0);
}

/// Copies a host C string into a newly allocated guest heap buffer (caller owns and frees it).
pub(super) fn copy_host_text_to_guest(host_text: *const c_char) -> u32 {
    if host_text.is_null() {
        return 0;
    }
    let bytes = unsafe { CStr::from_ptr(host_text) }.to_bytes();
    heap().strdup(bytes)
}

/// Copies host bytes into a newly allocated guest heap buffer (non-null 1-byte slot when empty).
pub(super) fn copy_bytes_to_guest(host_data: *const u8, length: usize) -> Option<u32> {
    if host_data.is_null() {
        return Some(0);
    }
    let alloc_size = u32::try_from(length.max(1)).ok()?;
    let guest_address = heap().malloc(alloc_size);
    if guest_address == 0 {
        return None;
    }
    if length > 0 {
        let slice = unsafe { std::slice::from_raw_parts(host_data, length) };
        mem().write_bytes(guest_address, slice);
    } else {
        mem().write_u8(guest_address, 0);
    }
    Some(guest_address)
}

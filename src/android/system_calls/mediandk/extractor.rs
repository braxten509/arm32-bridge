//! Android `AMediaExtractor_*` bridge for 32-bit games (all 21 API 28 extractor functions).
//!
//! Used by `super::handler`. Uses `super::{codec_crypto, data_source, format, host}` and
//! `crate::engine::runtime`.
//!
//! Wraps 64-bit `AMediaExtractor*` pointers in opaque 32-bit handles with atomic single-delete
//! teardown, retains custom data-source callback state while attached, and copies `PsshInfo`
//! payloads into owned buffers under lock before marshaling into 32-bit guest memory.
//!
//! Main parts, in order: `ExtractorEntry` table, `handler` dispatch for all 21 extractor calls,
//! and `get_pssh_info` LP64-to-LP32 marshaling.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::codec_crypto::wrap_crypto_info;
use super::data_source::{lookup_data_source, DataSourceState};
use super::format;
use super::host::{
    mapped_range, next_handle, read_guest_text, resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const GUEST_PSSH_ENTRY_SIZE: usize = 24;

struct ExtractorEntry {
    host: usize,
    closing: AtomicBool,
    pssh_lock: Mutex<()>,
    pssh_guest: Mutex<Option<u32>>,
    data_source_state: Mutex<Option<Arc<DataSourceState>>>,
}

#[repr(C)]
struct HostPsshEntry {
    uuid: [u8; 16],
    data_length: usize,
    data: *const u8,
}

struct OwnedPsshEntry {
    uuid: [u8; 16],
    payload: Option<Vec<u8>>,
}

fn extractors() -> &'static Mutex<HashMap<u32, Arc<ExtractorEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<ExtractorEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_extractor(handle: u32) -> Option<Arc<ExtractorEntry>> {
    extractors()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .filter(|entry| !entry.closing.load(Ordering::Acquire))
        .map(Arc::clone)
}

/// Dispatches all 21 Android API 28 `AMediaExtractor_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaExtractor_new" => handler!(|uc, args| {
            let Some(symbol) = resolve_symbol("AMediaExtractor_new") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn() -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let created = without_gil(move || call());
            if created.is_null() {
                return Ret::U32(0);
            }
            let handle = next_handle();
            extractors().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
                handle,
                Arc::new(ExtractorEntry {
                    host: created as usize,
                    closing: AtomicBool::new(false),
                    pssh_lock: Mutex::new(()),
                    pssh_guest: Mutex::new(None),
                    data_source_state: Mutex::new(None),
                }),
            );
            Ret::U32(handle)
        }),
        "AMediaExtractor_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::U32(AMEDIA_OK as u32);
            }
            let removed = extractors()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(entry) = removed else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            if entry.closing.swap(true, Ordering::AcqRel) {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaExtractor_delete") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let entry_for_delete = Arc::clone(&entry);
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            // Keep data_source_state alive until host delete drains callbacks and lock pssh_lock against copies.
            let status = without_gil(move || {
                let _pssh = entry_for_delete
                    .pssh_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                call(entry_for_delete.host as *mut c_void)
            });
            if let Some(pssh_address) = entry
                .pssh_guest
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
            {
                if pssh_address != 0 {
                    heap().free(pssh_address);
                }
            }
            *entry
                .data_source_state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = None;
            Ret::U32(status as u32)
        }),
        "AMediaExtractor_setDataSourceFd" => handler!(|uc, args| {
            let (handle, descriptor, offset, length) = (args.u32(), args.i32(), args.i64(), args.i64());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_setDataSourceFd") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let entry_for_call = Arc::clone(&entry);
            let call: extern "C" fn(*mut c_void, i32, i64, i64) -> i32 = unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || {
                let _pssh = entry_for_call
                    .pssh_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if entry_for_call.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(entry_for_call.host as *mut c_void, descriptor, offset, length)
            });
            if status == AMEDIA_OK {
                *entry
                    .data_source_state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = None;
            }
            Ret::U32(status as u32)
        }),
        "AMediaExtractor_setDataSource" => handler!(|uc, args| {
            let (handle, location_address) = (args.u32(), args.u32());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(location) = read_guest_text(location_address) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_setDataSource") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let entry_for_call = Arc::clone(&entry);
            let call: extern "C" fn(*mut c_void, *const c_char) -> i32 = unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || {
                let _pssh = entry_for_call
                    .pssh_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if entry_for_call.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(entry_for_call.host as *mut c_void, location.as_ptr())
            });
            if status == AMEDIA_OK {
                *entry
                    .data_source_state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = None;
            }
            Ret::U32(status as u32)
        }),
        "AMediaExtractor_setDataSourceCustom" => handler!(|uc, args| {
            let (handle, source_handle) = (args.u32(), args.u32());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some((host_source, source_state)) = lookup_data_source(source_handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_setDataSourceCustom") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let entry_for_call = Arc::clone(&entry);
            let previous_state = entry
                .data_source_state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .replace(Arc::clone(&source_state));
            let call: extern "C" fn(*mut c_void, *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || {
                let _pssh = entry_for_call
                    .pssh_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if entry_for_call.closing.load(Ordering::Acquire) {
                    return AMEDIA_ERROR_INVALID_OBJECT;
                }
                call(entry_for_call.host as *mut c_void, host_source as *mut c_void)
            });
            if status != AMEDIA_OK {
                *entry
                    .data_source_state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = previous_state;
            } else {
                drop(previous_state);
            }
            Ret::U32(status as u32)
        }),
        "AMediaExtractor_getTrackCount" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getTrackCount") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> usize = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void)) as u32)
        }),
        "AMediaExtractor_getTrackFormat" => handler!(|uc, args| {
            let (handle, track_index) = (args.u32(), args.u32() as usize);
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getTrackFormat") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void, usize) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let host_format = without_gil(move || call(host_extractor as *mut c_void, track_index));
            Ret::U32(format::wrap(host_format))
        }),
        "AMediaExtractor_getFileFormat" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getFileFormat") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let host_format = without_gil(move || call(host_extractor as *mut c_void));
            Ret::U32(format::wrap(host_format))
        }),
        "AMediaExtractor_selectTrack" | "AMediaExtractor_unselectTrack" => handler!(|uc, args| {
            let (handle, track_index) = (args.u32(), args.u32() as usize);
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void, usize) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void, track_index)) as u32)
        }),
        "AMediaExtractor_readSampleData" => handler!(|uc, args| {
            let (handle, buffer_address, capacity) = (args.u32(), args.u32(), args.u32());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32((-1i32) as u32);
            };
            if capacity > 0 && !mapped_range(buffer_address, u64::from(capacity)) {
                return Ret::U32((-1i32) as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaExtractor_readSampleData") else {
                return Ret::U32((-1i32) as u32);
            };
            let host_extractor = entry.host;
            let host_buffer = mem().host_or_null(buffer_address) as usize;
            let call: extern "C" fn(*mut c_void, *mut u8, usize) -> isize = unsafe { std::mem::transmute(symbol) };
            let read_bytes =
                without_gil(move || call(host_extractor as *mut c_void, host_buffer as *mut u8, capacity as usize));
            Ret::U32(read_bytes as i32 as u32)
        }),
        "AMediaExtractor_getSampleFlags" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getSampleFlags") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void)))
        }),
        "AMediaExtractor_getSampleTrackIndex" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32((-1i32) as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getSampleTrackIndex") else {
                return Ret::U32((-1i32) as u32);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void)) as u32)
        }),
        "AMediaExtractor_getSampleTime" | "AMediaExtractor_getCachedDuration" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U64((-1i64) as u64);
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U64((-1i64) as u64);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> i64 = unsafe { std::mem::transmute(symbol) };
            Ret::U64(without_gil(move || call(host_extractor as *mut c_void)) as u64)
        }),
        "AMediaExtractor_getSampleSize" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32((-1i32) as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getSampleSize") else {
                return Ret::U32((-1i32) as u32);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> isize = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void)) as i32 as u32)
        }),
        "AMediaExtractor_getSampleFormat" => handler!(|uc, args| {
            let (handle, format_handle) = (args.u32(), args.u32());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(host_format) = format::lookup(format_handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getSampleFormat") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_extractor = entry.host;
            let format_address = host_format as usize;
            let call: extern "C" fn(*mut c_void, *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void, format_address as *mut c_void)) as u32)
        }),
        "AMediaExtractor_advance" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_advance") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> bool = unsafe { std::mem::transmute(symbol) };
            Ret::U32(u32::from(without_gil(move || call(host_extractor as *mut c_void))))
        }),
        "AMediaExtractor_seekTo" => handler!(|uc, args| {
            let (handle, position_us, mode) = (args.u32(), args.i64(), args.i32());
            let Some(entry) = lookup_extractor(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_seekTo") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void, i64, i32) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_extractor as *mut c_void, position_us, mode)) as u32)
        }),
        "AMediaExtractor_getPsshInfo" => handler!(|uc, args| { Ret::U32(get_pssh_info(args.u32())) }),
        "AMediaExtractor_getSampleCryptoInfo" => handler!(|uc, args| {
            let Some(entry) = lookup_extractor(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaExtractor_getSampleCryptoInfo") else {
                return Ret::U32(0);
            };
            let host_extractor = entry.host;
            let call: extern "C" fn(*mut c_void) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let host_info = without_gil(move || call(host_extractor as *mut c_void));
            Ret::U32(wrap_crypto_info(host_info))
        }),
        _ => None,
    }
}

fn get_pssh_info(handle: u32) -> u32 {
    let Some(entry) = lookup_extractor(handle) else {
        return 0;
    };
    let Some(symbol) = resolve_symbol("AMediaExtractor_getPsshInfo") else {
        return 0;
    };
    let entry_for_call = Arc::clone(&entry);
    let call: extern "C" fn(*mut c_void) -> *const usize = unsafe { std::mem::transmute(symbol) };
    // Copy borrowed PSSH entries while pssh_lock guards against setDataSource and delete.
    let owned_entries: Option<Vec<OwnedPsshEntry>> = without_gil(move || {
        let _pssh = entry_for_call
            .pssh_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_call.closing.load(Ordering::Acquire) {
            return None;
        }
        let host_info = call(entry_for_call.host as *mut c_void);
        if host_info.is_null() {
            return None;
        }
        let entry_count = unsafe { *host_info };
        let entries_pointer = unsafe { host_info.add(1).cast::<HostPsshEntry>() };
        let host_entries = if entry_count == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(entries_pointer, entry_count) }
        };
        let mut copied = Vec::with_capacity(entry_count);
        for item in host_entries {
            let payload = if item.data_length > 0 && !item.data.is_null() {
                Some(unsafe { std::slice::from_raw_parts(item.data, item.data_length) }.to_vec())
            } else {
                None
            };
            copied.push(OwnedPsshEntry {
                uuid: item.uuid,
                payload,
            });
        }
        Some(copied)
    });
    let Some(owned_entries) = owned_entries else {
        return 0;
    };
    let Some(header_bytes) = owned_entries
        .len()
        .checked_mul(GUEST_PSSH_ENTRY_SIZE)
        .and_then(|bytes| bytes.checked_add(4))
    else {
        return 0;
    };
    let mut total_bytes = header_bytes;
    for item in &owned_entries {
        if let Some(ref bytes) = item.payload {
            let Some(next) = total_bytes.checked_add(bytes.len()) else {
                return 0;
            };
            total_bytes = next;
        }
    }
    let Ok(alloc_size) = u32::try_from(total_bytes) else {
        return 0;
    };
    let guest_base = heap().malloc(alloc_size);
    if guest_base == 0 {
        return 0;
    }
    let memory = mem();
    memory.write_u32(guest_base, owned_entries.len() as u32);
    let mut payload_cursor = guest_base + header_bytes as u32;
    for (index, item) in owned_entries.iter().enumerate() {
        let slot = guest_base + 4 + (index * GUEST_PSSH_ENTRY_SIZE) as u32;
        memory.write_bytes(slot, &item.uuid);
        if let Some(ref payload) = item.payload {
            memory.write_u32(slot + 16, payload.len() as u32);
            memory.write_bytes(payload_cursor, payload);
            memory.write_u32(slot + 20, payload_cursor);
            payload_cursor += payload.len() as u32;
        } else {
            memory.write_u32(slot + 16, 0);
            memory.write_u32(slot + 20, 0);
        }
    }
    let old = entry
        .pssh_guest
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .replace(guest_base);
    if let Some(previous) = old {
        if previous != 0 {
            heap().free(previous);
        }
    }
    guest_base
}

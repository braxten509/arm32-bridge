//! Android `AImage_*` bridge for 32-bit games (all 12 API 24–28 image functions).
//!
//! Used by `super::handler` and `super::image_reader` (for handle registration and plane cleanup).
//! Uses `super::host`, `super::super::egl` (for `AHardwareBuffer*` handles), and
//! `crate::engine::runtime`.
//!
//! Wraps acquired host `AImage*` pointers in opaque 32-bit handles, copies CPU-accessible planes
//! into owned byte buffers under parent-reader and image locks before publishing into guest heap
//! memory, and returns `AMEDIA_ERROR_INVALID_PARAMETER` for null image handles per `NdkImage.h`.
//!
//! Main parts, in order: `ImageEntry` table and reader helpers, `handler` dispatch, and
//! `delete_image`/`get_plane_data`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::super::egl;
use super::host::{
    copy_bytes_to_guest, mapped_range, next_handle, resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNKNOWN, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

#[repr(C)]
#[derive(Default)]
struct HostCropRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

struct ImageEntry {
    host: usize,
    owner_reader: u32,
    closing: AtomicBool,
    reader_closing: Arc<AtomicBool>,
    plane_copy_lock: Arc<Mutex<()>>,
    image_lock: Mutex<()>,
    plane_copies: Mutex<HashMap<i32, u32>>,
}

fn images() -> &'static Mutex<HashMap<u32, Arc<ImageEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<ImageEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolve_image(handle: u32) -> Result<Arc<ImageEntry>, i32> {
    if handle == 0 {
        return Err(AMEDIA_ERROR_INVALID_PARAMETER);
    }
    let entry = images()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .map(Arc::clone);
    match entry {
        Some(entry) if !entry.closing.load(Ordering::Acquire) && !entry.reader_closing.load(Ordering::Acquire) => {
            Ok(entry)
        }
        _ => Err(AMEDIA_ERROR_INVALID_OBJECT),
    }
}

pub(super) fn insert_image(
    host_image: usize,
    owner_reader: u32,
    reader_closing: Arc<AtomicBool>,
    plane_copy_lock: Arc<Mutex<()>>,
) -> u32 {
    let image_handle = next_handle();
    images().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        image_handle,
        Arc::new(ImageEntry {
            host: host_image,
            owner_reader,
            closing: AtomicBool::new(false),
            reader_closing,
            plane_copy_lock,
            image_lock: Mutex::new(()),
            plane_copies: Mutex::new(HashMap::new()),
        }),
    );
    image_handle
}

/// Frees cached guest plane copies of images owned by `reader_handle`, keeping image handles valid.
pub(super) fn clear_reader_plane_copies(reader_handle: u32) {
    let matching: Vec<Arc<ImageEntry>> = images()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .values()
        .filter(|entry| entry.owner_reader == reader_handle)
        .map(Arc::clone)
        .collect();
    for entry in matching {
        let addresses: Vec<u32> = entry
            .plane_copies
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .drain()
            .map(|(_, address)| address)
            .collect();
        for address in addresses {
            if address != 0 {
                heap().free(address);
            }
        }
    }
}

/// Dispatches all 12 Android API 28 `AImage_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AImage_delete" => handler!(|uc, args| {
            delete_image(args.u32(), None);
            Ret::Void
        }),
        "AImage_deleteAsync" => handler!(|uc, args| {
            delete_image(args.u32(), Some(args.i32()));
            Ret::Void
        }),
        "AImage_getWidth" | "AImage_getHeight" | "AImage_getFormat" | "AImage_getNumberOfPlanes" => {
            handler!(|uc, args| {
                let (handle, value_out) = (args.u32(), args.u32());
                let entry = match resolve_image(handle) {
                    Ok(entry) => entry,
                    Err(status) => return Ret::U32(status as u32),
                };
                if !mapped_range(value_out, 4) {
                    return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
                }
                let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                    return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
                };
                let call: extern "C" fn(*const c_void, *mut i32) -> i32 = unsafe { std::mem::transmute(symbol) };
                let mut value = 0i32;
                let status = call(entry.host as *const c_void, &mut value);
                if status == AMEDIA_OK {
                    mem().write_u32(value_out, value as u32);
                }
                Ret::U32(status as u32)
            })
        }
        "AImage_getCropRect" => handler!(|uc, args| {
            let (handle, rect_out) = (args.u32(), args.u32());
            let entry = match resolve_image(handle) {
                Ok(entry) => entry,
                Err(status) => return Ret::U32(status as u32),
            };
            if !mapped_range(rect_out, 16) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImage_getCropRect") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*const c_void, *mut HostCropRect) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut rect = HostCropRect::default();
            let status = call(entry.host as *const c_void, &mut rect);
            if status == AMEDIA_OK {
                let memory = mem();
                memory.write_u32(rect_out, rect.left as u32);
                memory.write_u32(rect_out + 4, rect.top as u32);
                memory.write_u32(rect_out + 8, rect.right as u32);
                memory.write_u32(rect_out + 12, rect.bottom as u32);
            }
            Ret::U32(status as u32)
        }),
        "AImage_getTimestamp" => handler!(|uc, args| {
            let (handle, timestamp_out) = (args.u32(), args.u32());
            let entry = match resolve_image(handle) {
                Ok(entry) => entry,
                Err(status) => return Ret::U32(status as u32),
            };
            if !mapped_range(timestamp_out, 8) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImage_getTimestamp") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*const c_void, *mut i64) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut timestamp = 0i64;
            let status = call(entry.host as *const c_void, &mut timestamp);
            if status == AMEDIA_OK {
                mem().write_u64(timestamp_out, timestamp as u64);
            }
            Ret::U32(status as u32)
        }),
        "AImage_getPlanePixelStride" | "AImage_getPlaneRowStride" => handler!(|uc, args| {
            let (handle, plane_index, value_out) = (args.u32(), args.i32(), args.u32());
            let entry = match resolve_image(handle) {
                Ok(entry) => entry,
                Err(status) => return Ret::U32(status as u32),
            };
            if !mapped_range(value_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*const c_void, i32, *mut i32) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut value = 0i32;
            let status = call(entry.host as *const c_void, plane_index, &mut value);
            if status == AMEDIA_OK {
                mem().write_u32(value_out, value as u32);
            }
            Ret::U32(status as u32)
        }),
        "AImage_getPlaneData" => handler!(|uc, args| {
            let (handle, plane_index, data_out, length_out) = (args.u32(), args.i32(), args.u32(), args.u32());
            Ret::U32(get_plane_data(handle, plane_index, data_out, length_out) as u32)
        }),
        "AImage_getHardwareBuffer" => handler!(|uc, args| {
            let (handle, buffer_out) = (args.u32(), args.u32());
            let entry = match resolve_image(handle) {
                Ok(entry) => entry,
                Err(status) => return Ret::U32(status as u32),
            };
            if !mapped_range(buffer_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImage_getHardwareBuffer") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*const c_void, *mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut host_buffer: *mut c_void = std::ptr::null_mut();
            let status = call(entry.host as *const c_void, &mut host_buffer);
            if status == AMEDIA_OK {
                mem().write_u32(buffer_out, egl::handle_for(host_buffer));
            }
            Ret::U32(status as u32)
        }),
        _ => None,
    }
}

fn delete_image(handle: u32, release_fence: Option<i32>) {
    if handle == 0 {
        return;
    }
    let removed = images()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&handle);
    let Some(entry) = removed else {
        return;
    };
    if entry.closing.swap(true, Ordering::AcqRel) {
        return;
    }
    let entry_for_delete = Arc::clone(&entry);
    match release_fence {
        None => {
            if let Some(symbol) = resolve_symbol("AImage_delete") {
                let call: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(symbol) };
                without_gil(move || {
                    let _image = entry_for_delete
                        .image_lock
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    call(entry_for_delete.host as *mut c_void);
                });
            }
        }
        Some(fence) => {
            if let Some(symbol) = resolve_symbol("AImage_deleteAsync") {
                let call: extern "C" fn(*mut c_void, i32) = unsafe { std::mem::transmute(symbol) };
                without_gil(move || {
                    let _image = entry_for_delete
                        .image_lock
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    call(entry_for_delete.host as *mut c_void, fence);
                });
            }
        }
    }
    let freed: Vec<u32> = entry
        .plane_copies
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .drain()
        .map(|(_, address)| address)
        .collect();
    for address in freed {
        if address != 0 {
            heap().free(address);
        }
    }
}

fn get_plane_data(handle: u32, plane_index: i32, data_out: u32, length_out: u32) -> i32 {
    let entry = match resolve_image(handle) {
        Ok(entry) => entry,
        Err(status) => return status,
    };
    if !mapped_range(data_out, 4) || !mapped_range(length_out, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AImage_getPlaneData") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let entry_for_copy = Arc::clone(&entry);
    let call: extern "C" fn(*const c_void, i32, *mut *mut u8, *mut i32) -> i32 = unsafe { std::mem::transmute(symbol) };
    // Copy plane bytes under parent-reader and image locks so teardown cannot free host memory mid-read.
    let (status, data_length, copied_bytes) = without_gil(move || {
        let _reader_guard = entry_for_copy
            .plane_copy_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _image_guard = entry_for_copy
            .image_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if entry_for_copy.closing.load(Ordering::Acquire) || entry_for_copy.reader_closing.load(Ordering::Acquire) {
            return (AMEDIA_ERROR_INVALID_OBJECT, 0, None);
        }
        let mut host_data: *mut u8 = std::ptr::null_mut();
        let mut length = 0i32;
        let status = call(
            entry_for_copy.host as *const c_void,
            plane_index,
            &mut host_data,
            &mut length,
        );
        if status != AMEDIA_OK {
            return (status, 0, None);
        }
        if host_data.is_null() || length <= 0 {
            return (AMEDIA_OK, length, None);
        }
        let bytes = unsafe { std::slice::from_raw_parts(host_data, length as usize) }.to_vec();
        (AMEDIA_OK, length, Some(bytes))
    });
    if status != AMEDIA_OK {
        return status;
    }
    let Some(bytes) = copied_bytes else {
        let memory = mem();
        memory.write_u32(data_out, 0);
        memory.write_u32(length_out, data_length as u32);
        return AMEDIA_OK;
    };
    let existing = entry
        .plane_copies
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&plane_index)
        .copied();
    let guest_pointer = match existing {
        Some(address) => address,
        None => {
            if entry.closing.load(Ordering::Acquire) || entry.reader_closing.load(Ordering::Acquire) {
                return AMEDIA_ERROR_INVALID_OBJECT;
            }
            let Some(allocated) = copy_bytes_to_guest(bytes.as_ptr(), bytes.len()) else {
                return AMEDIA_ERROR_UNKNOWN;
            };
            let mut copies = entry.plane_copies.lock().unwrap_or_else(|poison| poison.into_inner());
            if entry.closing.load(Ordering::Acquire) || entry.reader_closing.load(Ordering::Acquire) {
                drop(copies);
                heap().free(allocated);
                return AMEDIA_ERROR_INVALID_OBJECT;
            }
            copies.insert(plane_index, allocated);
            allocated
        }
    };
    let memory = mem();
    memory.write_u32(data_out, guest_pointer);
    memory.write_u32(length_out, data_length as u32);
    AMEDIA_OK
}

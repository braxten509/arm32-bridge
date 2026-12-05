//! `libandroid` `AHardwareBuffer` bridges for 32-bit Android games (API 26+).
//!
//! Used by `super::host::handler` and `super::super::vulkan::handles` (for refcount tracking of
//! Vulkan-exported `AHardwareBuffer`s). Uses `super::super::{egl, jni_host}`, `crate::engine::{log,
//! runtime}`, and `libandroid.so`.
//!
//! Opaque 64-bit `AHardwareBuffer*` handles share `egl`'s handle table so EGL client buffers and
//! sensor direct channels interoperate directly. CPU locks bridge 64-bit mapped memory through a
//! shared guest bounce buffer per host buffer so concurrent readers stay valid.
//!
//! Main parts, in order: format and usage constants, host FFI structs and lock/ref tables,
//! `handler` dispatch, and private description, lock, unlock, and native-handle copy helpers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, Once};

use super::super::egl::{forget_handle, handle_for, object_for, window_pixel_bytes};
use super::super::jni_host;
use crate::engine::log;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret};
use crate::handler;

/// `AHardwareBuffer_UsageFlags` mask for CPU write access.
const USAGE_CPU_WRITE_MASK: u64 = 0xF << 4;
/// Binary blob format (`width` is byte length, `height` is 1).
const FORMAT_BLOB: u32 = 0x21;
/// Multi-planar YUV formats whose planes cannot be safely represented as one flat span.
const FORMAT_YUV_420_888: u32 = 0x23;
const FORMAT_YUV_TEN_BIT_420: u32 = 0x36;
const FORMAT_YUV_TEN_BIT_422: u32 = 0x3C;
/// Upper sanity bound on file descriptors + integer metadata in one `native_handle_t`.
const MAX_NATIVE_HANDLE_INTS: usize = 4096;
/// Negative POSIX error codes returned directly by `AHardwareBuffer_*` APIs.
const ERROR_INVALID: i32 = -libc::EINVAL;
const ERROR_NO_MEMORY: i32 = -libc::ENOMEM;

/// Matches `<android/hardware_buffer.h>` `AHardwareBuffer_Desc` (40 bytes on ARM32 and ARM64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HardwareBufferDescription {
    width: u32,
    height: u32,
    layers: u32,
    format: u32,
    usage: u64,
    stride: u32,
    reserved_zero: u32,
    reserved_one: u64,
}

/// Matches `<cutils/native_handle.h>` header (`int version, numFds, numInts; int data[]`).
#[repr(C)]
struct NativeHandleHeader {
    version: i32,
    descriptor_count: i32,
    integer_count: i32,
}

struct ActiveHardwareLock {
    host_bits: usize,
    guest_copy: u32,
    byte_count: usize,
    lock_count: usize,
    writable: bool,
    description: HardwareBufferDescription,
    bounds: Option<[i32; 4]>,
}

struct CachedNativeHandle {
    guest_address: u32,
    bytes: Vec<u8>,
}

/// Active `AHardwareBuffer_lock` state per host buffer (shared across concurrent readers/BLOB locks).
static LOCKED_BUFFERS: Mutex<Option<HashMap<usize, ActiveHardwareLock>>> = Mutex::new(None);
/// Guest-held reference counts per host `AHardwareBuffer*` for handle and native-handle cleanup.
static BUFFER_REFS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
/// Guest copies of `native_handle_t` keyed by host `AHardwareBuffer*`, freed when the last guest ref drops.
static NATIVE_HANDLES: Mutex<Option<HashMap<usize, CachedNativeHandle>>> = Mutex::new(None);

#[link(name = "android")]
extern "C" {
    fn AHardwareBuffer_allocate(description: *const HardwareBufferDescription, out_buffer: *mut *mut c_void) -> i32;
    fn AHardwareBuffer_acquire(buffer: *mut c_void);
    fn AHardwareBuffer_release(buffer: *mut c_void);
    fn AHardwareBuffer_describe(buffer: *const c_void, out_description: *mut HardwareBufferDescription);
    fn AHardwareBuffer_lock(
        buffer: *mut c_void,
        usage: u64,
        fence: i32,
        bounds: *const [i32; 4],
        out_virtual_address: *mut *mut c_void,
    ) -> i32;
    fn AHardwareBuffer_unlock(buffer: *mut c_void, fence: *mut i32) -> i32;
    fn AHardwareBuffer_fromHardwareBuffer(env: *mut jni_sys::JNIEnv, object: jni_sys::jobject) -> *mut c_void;
    fn AHardwareBuffer_toHardwareBuffer(env: *mut jni_sys::JNIEnv, buffer: *mut c_void) -> jni_sys::jobject;
    fn AHardwareBuffer_sendHandleToUnixSocket(buffer: *const c_void, socket_descriptor: i32) -> i32;
    fn AHardwareBuffer_recvHandleFromUnixSocket(socket_descriptor: i32, out_buffer: *mut *mut c_void) -> i32;
    fn AHardwareBuffer_getNativeHandle(buffer: *const c_void) -> *const NativeHandleHeader;
}

/// Dispatches `AHardwareBuffer_*` calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AHardwareBuffer_allocate" => handler!(|uc, args| {
            let (description_guest, out_buffer) = (args.u32(), args.u32());
            if description_guest == 0 || out_buffer == 0 {
                return Ret::U32(ERROR_INVALID as u32);
            }
            let description = read_description(description_guest);
            let mut host_buffer: *mut c_void = std::ptr::null_mut();
            let status = unsafe { AHardwareBuffer_allocate(&description, &mut host_buffer) };
            if status == 0 {
                track_acquire(host_buffer);
                mem().write_u32(out_buffer, handle_for(host_buffer));
            }
            Ret::U32(status as u32)
        }),
        "AHardwareBuffer_acquire" => handler!(|uc, args| {
            let buffer = object_for(args.u32());
            if !buffer.is_null() {
                unsafe { AHardwareBuffer_acquire(buffer) };
                track_acquire(buffer);
            }
            Ret::Void
        }),
        "AHardwareBuffer_release" => handler!(|uc, args| {
            let guest_handle = args.u32();
            let buffer = object_for(guest_handle);
            if !buffer.is_null() {
                let last_guest_ref = track_release(buffer);
                unsafe { AHardwareBuffer_release(buffer) };
                if last_guest_ref {
                    drop_native_handle_copy(buffer);
                    forget_handle(guest_handle);
                }
            }
            Ret::Void
        }),
        "AHardwareBuffer_describe" => handler!(|uc, args| {
            let (buffer, out_description) = (object_for(args.u32()), args.u32());
            if !buffer.is_null() && out_description != 0 {
                let mut description = HardwareBufferDescription::default();
                unsafe { AHardwareBuffer_describe(buffer, &mut description) };
                write_description(out_description, &description);
            }
            Ret::Void
        }),
        "AHardwareBuffer_lock" => handler!(|uc, args| {
            let (buffer, usage, fence, bounds, out_virtual) =
                (object_for(args.u32()), args.u64(), args.i32(), args.u32(), args.u32());
            Ret::U32(lock_buffer(buffer, usage, fence, bounds, out_virtual) as u32)
        }),
        "AHardwareBuffer_unlock" => handler!(|uc, args| {
            let (buffer, fence_out) = (object_for(args.u32()), args.u32());
            Ret::U32(unlock_buffer(buffer, fence_out) as u32)
        }),
        "AHardwareBuffer_fromHardwareBuffer" => handler!(|uc, args| {
            let (guest_env, object) = (args.u32(), args.u32());
            if guest_env == 0 || object == 0 {
                return Ret::U32(0);
            }
            let host_buffer = unsafe { AHardwareBuffer_fromHardwareBuffer(jni_host::env(), jni_host::to_host(object)) };
            Ret::U32(handle_for(host_buffer))
        }),
        "AHardwareBuffer_toHardwareBuffer" => handler!(|uc, args| {
            let (guest_env, buffer) = (args.u32(), object_for(args.u32()));
            if guest_env == 0 || buffer.is_null() {
                return Ret::U32(0);
            }
            let java_object = unsafe { AHardwareBuffer_toHardwareBuffer(jni_host::env(), buffer) };
            Ret::U32(jni_host::to_guest(java_object))
        }),
        "AHardwareBuffer_sendHandleToUnixSocket" => handler!(|uc, args| {
            let (buffer, socket_descriptor) = (object_for(args.u32()) as usize, args.i32());
            let status = runtime::without_gil(move || unsafe {
                AHardwareBuffer_sendHandleToUnixSocket(buffer as *const c_void, socket_descriptor)
            });
            Ret::U32(status as u32)
        }),
        "AHardwareBuffer_recvHandleFromUnixSocket" => handler!(|uc, args| {
            let (socket_descriptor, out_buffer) = (args.i32(), args.u32());
            if out_buffer == 0 {
                return Ret::U32(ERROR_INVALID as u32);
            }
            let (status, host_buffer) = runtime::without_gil(move || {
                let mut host_buffer: *mut c_void = std::ptr::null_mut();
                let status = unsafe { AHardwareBuffer_recvHandleFromUnixSocket(socket_descriptor, &mut host_buffer) };
                (status, host_buffer as usize)
            });
            if status == 0 {
                let pointer = host_buffer as *mut c_void;
                track_acquire(pointer);
                mem().write_u32(out_buffer, handle_for(pointer));
            }
            Ret::U32(status as u32)
        }),
        "AHardwareBuffer_getNativeHandle" => handler!(|uc, args| {
            let buffer = object_for(args.u32());
            Ret::U32(native_handle_copy(buffer))
        }),
        _ => None,
    }
}

/// Records one guest-owned reference to a host `AHardwareBuffer*` acquired outside `libandroid`.
pub(in crate::android::system_calls) fn track_acquired_buffer(buffer: *mut c_void) {
    track_acquire(buffer);
}

fn track_acquire(buffer: *mut c_void) {
    if buffer.is_null() {
        return;
    }
    let mut guard = BUFFER_REFS.lock().unwrap_or_else(|poison| poison.into_inner());
    *guard
        .get_or_insert_with(HashMap::new)
        .entry(buffer as usize)
        .or_insert(0) += 1;
}

fn track_release(buffer: *mut c_void) -> bool {
    let mut guard = BUFFER_REFS.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return false;
    };
    let key = buffer as usize;
    let Some(count) = table.get_mut(&key) else {
        return false;
    };
    *count = count.saturating_sub(1);
    if *count == 0 {
        table.remove(&key);
        return true;
    }
    false
}

fn drop_native_handle_copy(buffer: *mut c_void) {
    let removed = NATIVE_HANDLES
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&(buffer as usize)));
    if let Some(cached) = removed {
        runtime::heap().free(cached.guest_address);
    }
}

fn read_description(guest_address: u32) -> HardwareBufferDescription {
    let memory = mem();
    HardwareBufferDescription {
        width: memory.read_u32(guest_address),
        height: memory.read_u32(guest_address + 4),
        layers: memory.read_u32(guest_address + 8),
        format: memory.read_u32(guest_address + 12),
        usage: memory.read_u64(guest_address + 16),
        stride: memory.read_u32(guest_address + 24),
        reserved_zero: memory.read_u32(guest_address + 28),
        reserved_one: memory.read_u64(guest_address + 32),
    }
}

fn write_description(guest_address: u32, description: &HardwareBufferDescription) {
    let memory = mem();
    memory.write_u32(guest_address, description.width);
    memory.write_u32(guest_address + 4, description.height);
    memory.write_u32(guest_address + 8, description.layers);
    memory.write_u32(guest_address + 12, description.format);
    memory.write_u64(guest_address + 16, description.usage);
    memory.write_u32(guest_address + 24, description.stride);
    memory.write_u32(guest_address + 28, description.reserved_zero);
    memory.write_u64(guest_address + 32, description.reserved_one);
}

fn linear_buffer_byte_size(description: &HardwareBufferDescription) -> Option<usize> {
    if matches!(
        description.format,
        FORMAT_YUV_420_888 | FORMAT_YUV_TEN_BIT_420 | FORMAT_YUV_TEN_BIT_422
    ) {
        return None;
    }
    if description.format == FORMAT_BLOB {
        return Some(description.width as usize);
    }
    let row_pixels = description.stride.max(description.width) as usize;
    let height = description.height as usize;
    row_pixels
        .checked_mul(height)?
        .checked_mul(window_pixel_bytes(description.format as i32))
}

fn merge_bounds(first: Option<[i32; 4]>, second: Option<[i32; 4]>) -> Option<[i32; 4]> {
    let (Some(left_bounds), Some(right_bounds)) = (first, second) else {
        return None;
    };
    Some([
        left_bounds[0].min(right_bounds[0]),
        left_bounds[1].min(right_bounds[1]),
        left_bounds[2].max(right_bounds[2]),
        left_bounds[3].max(right_bounds[3]),
    ])
}

fn lock_buffer(buffer: *mut c_void, usage: u64, fence: i32, bounds_guest: u32, out_virtual: u32) -> i32 {
    if buffer.is_null() || out_virtual == 0 {
        return ERROR_INVALID;
    }
    let bounds = if bounds_guest == 0 {
        None
    } else {
        let memory = mem();
        Some([
            memory.read_u32(bounds_guest) as i32,
            memory.read_u32(bounds_guest + 4) as i32,
            memory.read_u32(bounds_guest + 8) as i32,
            memory.read_u32(bounds_guest + 12) as i32,
        ])
    };
    let mut description = HardwareBufferDescription::default();
    unsafe { AHardwareBuffer_describe(buffer, &mut description) };
    let Some(byte_count) = linear_buffer_byte_size(&description) else {
        static REPORTED: Once = Once::new();
        REPORTED.call_once(|| {
            log::line("[bridge] AHardwareBuffer_lock on multi-planar YUV format is not supported in 32-bit mode");
        });
        return ERROR_INVALID;
    };
    let buffer_address = buffer as usize;
    let (status, host_bits) = runtime::without_gil(move || {
        let mut host_bits: *mut c_void = std::ptr::null_mut();
        let bounds_pointer = bounds
            .as_ref()
            .map_or(std::ptr::null(), |values| values as *const [i32; 4]);
        let status = unsafe {
            AHardwareBuffer_lock(
                buffer_address as *mut c_void,
                usage,
                fence,
                bounds_pointer,
                &mut host_bits,
            )
        };
        (status, host_bits as usize)
    });
    if status != 0 {
        return status;
    }
    let writable = usage & USAGE_CPU_WRITE_MASK != 0;
    let guest_copy = if host_bits == 0 {
        0
    } else {
        let mut locked = LOCKED_BUFFERS.lock().unwrap_or_else(|poison| poison.into_inner());
        let table = locked.get_or_insert_with(HashMap::new);
        if let Some(existing) = table.get_mut(&buffer_address) {
            existing.lock_count += 1;
            existing.writable |= writable;
            existing.bounds = merge_bounds(existing.bounds, bounds);
            existing.guest_copy
        } else {
            let allocation_size = u32::try_from(byte_count.max(1)).unwrap_or(0);
            let copy = if allocation_size == 0 {
                0
            } else {
                runtime::heap().malloc(allocation_size)
            };
            if copy == 0 {
                drop(locked);
                runtime::without_gil(move || unsafe {
                    AHardwareBuffer_unlock(buffer_address as *mut c_void, std::ptr::null_mut())
                });
                return ERROR_NO_MEMORY;
            }
            // Mirror the existing host buffer contents up front so untouched pixels remain intact on writeback.
            if byte_count > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(host_bits as *const u8, mem().host(copy), byte_count);
                }
            }
            table.insert(
                buffer_address,
                ActiveHardwareLock {
                    host_bits,
                    guest_copy: copy,
                    byte_count,
                    lock_count: 1,
                    writable,
                    description,
                    bounds,
                },
            );
            copy
        }
    };
    mem().write_u32(out_virtual, guest_copy);
    status
}

fn unlock_buffer(buffer: *mut c_void, fence_out: u32) -> i32 {
    if buffer.is_null() {
        return ERROR_INVALID;
    }
    let buffer_address = buffer as usize;
    let finished = {
        let mut locked = LOCKED_BUFFERS.lock().unwrap_or_else(|poison| poison.into_inner());
        locked.as_mut().and_then(|table| {
            let entry = table.get_mut(&buffer_address)?;
            if entry.lock_count > 1 {
                entry.lock_count -= 1;
                if entry.writable && entry.byte_count > 0 && entry.host_bits != 0 {
                    copy_guest_back(entry);
                }
                return None;
            }
            table.remove(&buffer_address)
        })
    };
    if let Some(entry) = finished {
        if entry.writable && entry.byte_count > 0 && entry.host_bits != 0 {
            copy_guest_back(&entry);
        }
        runtime::heap().free(entry.guest_copy);
    }
    let wants_fence = fence_out != 0;
    let (status, host_fence) = runtime::without_gil(move || {
        let mut host_fence = -1i32;
        let fence_pointer = if wants_fence {
            &mut host_fence as *mut i32
        } else {
            std::ptr::null_mut()
        };
        let status = unsafe { AHardwareBuffer_unlock(buffer_address as *mut c_void, fence_pointer) };
        (status, host_fence)
    });
    if status == 0 && wants_fence {
        mem().write_u32(fence_out, host_fence as u32);
    }
    status
}

fn copy_guest_back(entry: &ActiveHardwareLock) {
    let source_base = mem().host(entry.guest_copy) as *const u8;
    let destination_base = entry.host_bits as *mut u8;
    if let Some([left, top, right, bottom]) = entry.bounds {
        if entry.description.format != FORMAT_BLOB {
            let pixel_bytes = window_pixel_bytes(entry.description.format as i32);
            let stride_bytes = entry.description.stride.max(entry.description.width) as usize * pixel_bytes;
            let start_x = left.max(0).min(entry.description.width as i32) as usize;
            let end_x = right.max(0).min(entry.description.width as i32) as usize;
            let start_y = top.max(0).min(entry.description.height as i32) as usize;
            let end_y = bottom.max(0).min(entry.description.height as i32) as usize;
            if start_x < end_x && start_y < end_y {
                let row_bytes = (end_x - start_x) * pixel_bytes;
                let column_offset = start_x * pixel_bytes;
                for y in start_y..end_y {
                    let offset = y * stride_bytes + column_offset;
                    if offset + row_bytes <= entry.byte_count {
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source_base.add(offset),
                                destination_base.add(offset),
                                row_bytes,
                            );
                        }
                    }
                }
            }
            return;
        }
    }
    unsafe {
        std::ptr::copy_nonoverlapping(source_base, destination_base, entry.byte_count);
    }
}

fn native_handle_copy(buffer: *mut c_void) -> u32 {
    if buffer.is_null() {
        return 0;
    }
    let native = unsafe { AHardwareBuffer_getNativeHandle(buffer) };
    if native.is_null() {
        return 0;
    }
    let header = unsafe { &*native };
    if header.descriptor_count < 0 || header.integer_count < 0 {
        return 0;
    }
    let Some(extra_words) = (header.descriptor_count as usize).checked_add(header.integer_count as usize) else {
        return 0;
    };
    if extra_words > MAX_NATIVE_HANDLE_INTS {
        return 0;
    }
    let byte_count = (3 + extra_words) * 4;
    let raw_bytes = unsafe { std::slice::from_raw_parts(native as *const u8, byte_count) };
    let mut cache = NATIVE_HANDLES.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = cache.get_or_insert_with(HashMap::new);
    if let Some(existing) = table.get(&(buffer as usize)) {
        if existing.bytes == raw_bytes {
            return existing.guest_address;
        }
    }
    let copy = runtime::heap().malloc(byte_count as u32);
    if copy == 0 {
        return 0;
    }
    mem().write_bytes(copy, raw_bytes);
    if let Some(previous) = table.insert(
        buffer as usize,
        CachedNativeHandle {
            guest_address: copy,
            bytes: raw_bytes.to_vec(),
        },
    ) {
        runtime::heap().free(previous.guest_address);
    }
    copy
}

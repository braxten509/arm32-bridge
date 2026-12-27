//! CoreVideo and CoreMedia special 32-bit adapters needing guest-memory mirrors or ABI packing.
//!
//! Used by `apple::register`. Bridges `CVPixelBuffer` base-address locking (mirroring host pixel
//! bytes into guest memory on lock and syncing writes back on unlock), `CVOpenGLESTextureCache`'s
//! packed 64-bit format/type call, `CMBlockBufferGetDataPointer`, and
//! `CMAudioFormatDescriptionGetStreamBasicDescription`.
//!
//! Uses `arm32_bridge::engine::runtime`, `super::{host_fn, object_to_guest, object_to_host}`,
//! and `super::super::{alloc, alloc_permanent, free, function}`.
//!
//! Main parts, in order: guest-mirror tables, public `register` (pixel buffer lock/base/release,
//! texture cache creation, block-buffer pointer, and audio format description), and the mirror
//! helpers, two of which `super::accelerate` also uses.

use std::collections::HashMap;
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::{host_fn, object_to_guest, object_to_host};

const LOCK_READ_ONLY: u64 = 1;
const RETURN_INVALID_ARGUMENT: i32 = -6661;
const BLOCK_BUFFER_PARAM_ERROR: i32 = -12760;
const ASBD_SIZE: u32 = 40;

/// Guest pixel mirror backing a host `CVPixelBuffer` while locked or referenced by guest code.
#[derive(Clone, Copy)]
struct PixelMirror {
    guest: u32,
    size: usize,
    host_base: usize,
}

static PIXEL_MIRRORS: Mutex<Option<HashMap<usize, PixelMirror>>> = Mutex::new(None);
static BLOCK_MIRRORS: Mutex<Option<HashMap<usize, (u32, usize)>>> = Mutex::new(None);
static FORMAT_DESCRIPTIONS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);

/// Registers special 32-bit CoreVideo and CoreMedia C handlers that cannot be auto-wrapped.
pub fn register() {
    super::super::function(
        "CVPixelBufferLockBaseAddress",
        handler!(|uc, args| {
            let (buffer, flags) = (object_to_host(args.u32()), args.u64());
            let Some(lock) = host_fn!("CVPixelBufferLockBaseAddress": unsafe extern "C" fn(usize, u64) -> i32) else {
                return super::no_host_function(uc, "CVPixelBufferLockBaseAddress");
            };
            let status = unsafe { lock(buffer, flags) };
            if status == 0 && buffer != 0 {
                sync_host_to_guest(buffer);
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "CVPixelBufferUnlockBaseAddress",
        handler!(|uc, args| {
            let (buffer, flags) = (object_to_host(args.u32()), args.u64());
            let Some(unlock) = host_fn!("CVPixelBufferUnlockBaseAddress": unsafe extern "C" fn(usize, u64) -> i32)
            else {
                return super::no_host_function(uc, "CVPixelBufferUnlockBaseAddress");
            };
            if buffer != 0 && flags & LOCK_READ_ONLY == 0 {
                sync_guest_to_host(buffer);
            }
            Ret::U32(unsafe { unlock(buffer, flags) } as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "CVPixelBufferGetBaseAddress",
        handler!(|_uc, args| {
            let buffer = object_to_host(args.u32());
            if buffer == 0 {
                return Ret::U32(0);
            }
            Ret::U32(ensure_pixel_mirror(buffer).map_or(0, |mirror| mirror.guest))
        })
        .unwrap(),
    );
    super::super::function(
        "CVPixelBufferGetBaseAddressOfPlane",
        handler!(|_uc, args| {
            let (buffer, plane) = (object_to_host(args.u32()), args.u32() as usize);
            if buffer == 0 {
                return Ret::U32(0);
            }
            let plane_host =
                host_fn!("CVPixelBufferGetBaseAddressOfPlane": unsafe extern "C" fn(usize, usize) -> usize)
                    .map_or(0, |get| unsafe { get(buffer, plane) });
            if plane_host == 0 {
                return Ret::U32(0);
            }
            let Some(mirror) = ensure_pixel_mirror(buffer) else {
                return Ret::U32(0);
            };
            let offset = plane_host.saturating_sub(mirror.host_base);
            if offset < mirror.size {
                Ret::U32(mirror.guest + offset as u32)
            } else {
                Ret::U32(0)
            }
        })
        .unwrap(),
    );
    for name in ["CVPixelBufferRelease", "CVBufferRelease"] {
        super::super::function(
            name,
            handler!(|_uc, args| {
                let buffer = object_to_host(args.u32());
                if buffer != 0 {
                    if let Some(release) = host_fn!("CVPixelBufferRelease": unsafe extern "C" fn(usize)) {
                        unsafe { release(buffer) };
                    }
                    // Free the guest pixel mirror once the host pixel buffer has dropped.
                    let gone = host_fn!("CVPixelBufferGetBaseAddress": unsafe extern "C" fn(usize) -> usize)
                        .is_some_and(|get| unsafe { get(buffer) } == 0);
                    if gone {
                        if let Some(mirror) = PIXEL_MIRRORS
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .as_mut()
                            .and_then(|table| table.remove(&buffer))
                        {
                            super::super::free(mirror.guest);
                        }
                    }
                }
                Ret::Void
            })
            .unwrap(),
        );
    }
    // CVOpenGLESTextureCacheCreateTextureFromImage packs (format, type) into one 64-bit arg on arm64.
    super::super::function(
        "CVOpenGLESTextureCacheCreateTextureFromImage",
        handler!(|uc, args| {
            let allocator = args.u32() as usize;
            let cache = object_to_host(args.u32());
            let image = object_to_host(args.u32());
            let attributes = object_to_host(args.u32());
            let target = args.u32();
            let internal_format = args.i32();
            let width = args.i32();
            let height = args.i32();
            let format = args.u32();
            let kind = args.u32();
            let plane = args.u32() as usize;
            let out = args.u32();
            type Create =
                unsafe extern "C" fn(usize, usize, usize, usize, u32, i32, i32, i32, u64, usize, *mut usize) -> i32;
            let Some(create) = host_fn!("CVOpenGLESTextureCacheCreateTextureFromImage": Create) else {
                return super::no_host_function(uc, "CVOpenGLESTextureCacheCreateTextureFromImage");
            };
            if out == 0 {
                return Ret::U32(RETURN_INVALID_ARGUMENT as u32);
            }
            let format_and_type = u64::from(format) | (u64::from(kind) << 32);
            let mut texture = 0usize;
            let status = unsafe {
                create(
                    allocator,
                    cache,
                    image,
                    attributes,
                    target,
                    internal_format,
                    width,
                    height,
                    format_and_type,
                    plane,
                    &mut texture,
                )
            };
            mem().write_u32(out, if status == 0 { object_to_guest(texture) } else { 0 });
            Ret::U32(status as u32)
        })
        .unwrap(),
    );
    // CMBlockBufferGetDataPointer(block, offset, *lengthAtOffset, *totalLength, *dataPointerOut).
    super::super::function(
        "CMBlockBufferGetDataPointer",
        handler!(|uc, args| {
            let (block, offset, at_offset, total_out, pointer_out) = (
                object_to_host(args.u32()),
                args.u32() as usize,
                args.u32(),
                args.u32(),
                args.u32(),
            );
            type GetPtr = unsafe extern "C" fn(usize, usize, *mut usize, *mut usize, *mut usize) -> i32;
            let Some(get_pointer) = host_fn!("CMBlockBufferGetDataPointer": GetPtr) else {
                return super::no_host_function(uc, "CMBlockBufferGetDataPointer");
            };
            let (mut host_at_offset, mut host_total, mut host_pointer) = (0usize, 0usize, 0usize);
            let status = unsafe { get_pointer(block, offset, &mut host_at_offset, &mut host_total, &mut host_pointer) };
            if status != 0 {
                return Ret::U32(status as u32);
            }
            if at_offset != 0 {
                mem().write_u32(at_offset, host_at_offset as u32);
            }
            if total_out != 0 {
                mem().write_u32(total_out, host_total as u32);
            }
            if pointer_out != 0 {
                let guest_base = ensure_block_mirror(block, host_total);
                let guest_pointer = if guest_base != 0 {
                    guest_base + offset as u32
                } else {
                    return Ret::U32(BLOCK_BUFFER_PARAM_ERROR as u32);
                };
                mem().write_u32(pointer_out, guest_pointer);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    // CMAudioFormatDescriptionGetStreamBasicDescription(description) -> const ASBD* in guest memory.
    super::super::function(
        "CMAudioFormatDescriptionGetStreamBasicDescription",
        handler!(|_uc, args| {
            let description = object_to_host(args.u32());
            if description == 0 {
                return Ret::U32(0);
            }
            let host =
                host_fn!("CMAudioFormatDescriptionGetStreamBasicDescription": unsafe extern "C" fn(usize) -> usize)
                    .map_or(0, |get| unsafe { get(description) });
            if host == 0 {
                return Ret::U32(0);
            }
            let guest = *FORMAT_DESCRIPTIONS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .entry(description)
                .or_insert_with(|| super::super::alloc_permanent(ASBD_SIZE, 4));
            let bytes = unsafe { std::slice::from_raw_parts(host as *const u8, ASBD_SIZE as usize) };
            mem().write_bytes(guest, bytes);
            Ret::U32(guest)
        })
        .unwrap(),
    );
}

fn ensure_pixel_mirror(buffer: usize) -> Option<PixelMirror> {
    let host_base = host_fn!("CVPixelBufferGetBaseAddress": unsafe extern "C" fn(usize) -> usize)
        .map_or(0, |get| unsafe { get(buffer) });
    let size = host_fn!("CVPixelBufferGetDataSize": unsafe extern "C" fn(usize) -> usize)
        .map_or(0, |get| unsafe { get(buffer) });
    if host_base == 0 || size == 0 {
        return None;
    }
    let mut table = PIXEL_MIRRORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    if let Some(&existing) = map.get(&buffer) {
        if existing.size == size && existing.host_base == host_base {
            return Some(existing);
        }
    }
    let guest = super::super::alloc(size as u32);
    if guest == 0 {
        if let Some(stale) = map.remove(&buffer) {
            super::super::free(stale.guest);
        }
        return None;
    }
    if let Some(old) = map.remove(&buffer) {
        super::super::free(old.guest);
    }
    let source = unsafe { std::slice::from_raw_parts(host_base as *const u8, size) };
    mem().write_bytes(guest, source);
    let mirror = PixelMirror { guest, size, host_base };
    map.insert(buffer, mirror);
    Some(mirror)
}

/// The guest mirror of the byte at `host` in a pixel buffer, for the planes a `vImage` call names;
/// 0 when the byte is not the buffer's.
pub(super) fn mirrored_address(buffer: usize, host: u64) -> u32 {
    ensure_pixel_mirror(buffer).map_or(0, |mirror| match (host as usize).checked_sub(mirror.host_base) {
        Some(offset) if offset < mirror.size => mirror.guest + offset as u32,
        _ => 0,
    })
}

/// Shows the game the pixels a host call has just written into a pixel buffer.
pub(super) fn refresh_mirror(buffer: usize) {
    sync_host_to_guest(buffer);
}

fn sync_host_to_guest(buffer: usize) {
    if let Some(mirror) = ensure_pixel_mirror(buffer) {
        let source = unsafe { std::slice::from_raw_parts(mirror.host_base as *const u8, mirror.size) };
        mem().write_bytes(mirror.guest, source);
    }
}

fn sync_guest_to_host(buffer: usize) {
    let entry = PIXEL_MIRRORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| {
            map.get(&buffer)
                .map(|mirror| (mirror.guest, mirror.size, mirror.host_base))
        });
    if let Some((guest, size, host_base)) = entry {
        let memory = mem();
        let bytes = memory.bytes(guest, size);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), host_base as *mut u8, size) };
    }
}

fn ensure_block_mirror(block: usize, total: usize) -> u32 {
    let mut table = BLOCK_MIRRORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    if let Some(&(guest, size)) = map.get(&block) {
        if size == total {
            return guest;
        }
    }
    let guest = super::super::alloc_permanent(total.max(1) as u32, 4);
    if total > 0 {
        type CopyBytes = unsafe extern "C" fn(usize, usize, usize, *mut u8) -> i32;
        if let Some(copy_bytes) = host_fn!("CMBlockBufferCopyDataBytes": CopyBytes) {
            unsafe { copy_bytes(block, 0, total, mem().host(guest)) };
        }
    }
    map.insert(block, (guest, total));
    guest
}

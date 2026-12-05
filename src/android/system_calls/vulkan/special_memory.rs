//! Hand-written Vulkan memory, buffer, and image tracking handlers.
//!
//! Used by `super::handler` alongside `super::special` and `super::special_data`. Uses
//! `super::{handles, host_symbol, memory, MarshalArena}`, `super::super::vulkan_generated`, and
//! `crate::engine::runtime`.
//!
//! Covers `vkAllocateMemory`, `vkFreeMemory`, `vkMapMemory`, `vkUnmapMemory`,
//! `vkFlushMappedMemoryRanges`, `vkInvalidateMappedMemoryRanges`, plus buffer and image creation,
//! destruction, and binding so shadow memory knows which allocations may be written by the GPU.
//!
//! Main parts, in order: `handler()` dispatch, sparse-bind tracking, and mapped-range helpers.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::vulkan_generated::{
    marshal_vk_buffer_create_info_in, marshal_vk_image_create_info_in, marshal_vk_memory_allocate_info_in,
    write_vk_bind_buffer_memory_info_to_host, write_vk_bind_image_memory_info_to_host,
    write_vk_mapped_memory_range_to_host, ALIGN64_VK_BIND_BUFFER_MEMORY_INFO, ALIGN64_VK_BIND_IMAGE_MEMORY_INFO,
    ALIGN64_VK_MAPPED_MEMORY_RANGE, SIZE32_VK_BIND_BUFFER_MEMORY_INFO, SIZE32_VK_BIND_IMAGE_MEMORY_INFO,
    SIZE32_VK_BIND_SPARSE_INFO, SIZE32_VK_MAPPED_MEMORY_RANGE, SIZE32_VK_SPARSE_BUFFER_MEMORY_BIND_INFO,
    SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND, SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND_INFO,
    SIZE32_VK_SPARSE_IMAGE_OPAQUE_MEMORY_BIND_INFO, SIZE32_VK_SPARSE_MEMORY_BIND, SIZE64_VK_BIND_BUFFER_MEMORY_INFO,
    SIZE64_VK_BIND_IMAGE_MEMORY_INFO, SIZE64_VK_MAPPED_MEMORY_RANGE,
};
use super::{
    guest_range_mapped, handles, host_symbol, host_symbol_for_device, memory as vk_memory, MarshalArena,
    VK_ERROR_EXTENSION_NOT_PRESENT,
};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

/// Dispatches Vulkan device-memory and buffer/image resource-binding calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "vkAllocateMemory" => handler!(|uc, args| {
            let (device, allocate_info, _allocator, out_memory) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkAllocateMemory");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let (allocation_size, memory_type_index) = if allocate_info != 0 {
                (memory.read_u64(allocate_info + 8), memory.read_u32(allocate_info + 16))
            } else {
                (0, 0)
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_memory_allocate_info_in(&mut arena, allocate_info) as *const c_void;
            let mut host_memory: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_memory) };
            if result >= 0 {
                vk_memory::record_allocation(device, host_memory, allocation_size, memory_type_index);
                if out_memory != 0 {
                    memory.write_u64(out_memory, host_memory);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkFreeMemory" => handler!(|uc, args| {
            let (device, memory_handle, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::forget_memory(device, memory_handle);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkFreeMemory");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, memory_handle, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkMapMemory" => handler!(|uc, args| {
            let (device, memory_handle, offset, size, flags, out_pointer) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u32(),
                args.u32(),
            );
            Ret::U32(vk_memory::map_memory(device, memory_handle, offset, size, flags, out_pointer) as u32)
        }),
        "vkUnmapMemory" => handler!(|uc, args| {
            let (device, memory_handle) = (handles::host_handle(args.u32()), args.u64());
            vk_memory::unmap_memory(device, memory_handle);
            Ret::Void
        }),
        "vkFlushMappedMemoryRanges" => handler!(|uc, args| {
            let (device, count, ranges_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkFlushMappedMemoryRanges");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let ranges = read_guest_memory_ranges(ranges_guest, count as usize);
            vk_memory::copy_ranges_guest_to_host(device, &ranges);
            let mut arena = MarshalArena::new();
            let host_ranges = marshal_memory_ranges(&mut arena, ranges_guest, count as usize);
            let function: unsafe extern "C" fn(usize, u32, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            Ret::U32(unsafe { function(device, count, host_ranges) } as u32)
        }),
        "vkInvalidateMappedMemoryRanges" => handler!(|uc, args| {
            let (device, count, ranges_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkInvalidateMappedMemoryRanges");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let ranges = read_guest_memory_ranges(ranges_guest, count as usize);
            let mut arena = MarshalArena::new();
            let host_ranges = marshal_memory_ranges(&mut arena, ranges_guest, count as usize);
            let function: unsafe extern "C" fn(usize, u32, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, count, host_ranges) };
            if result >= 0 {
                vk_memory::copy_ranges_host_to_guest(device, &ranges);
            }
            Ret::U32(result as u32)
        }),
        "vkCreateBuffer" => handler!(|uc, args| {
            let (device, create_info, _allocator, out_buffer) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateBuffer");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let usage = if create_info != 0 {
                mem().read_u32(create_info + 24)
            } else {
                0
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_buffer_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_buffer: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_buffer) };
            if result >= 0 {
                vk_memory::record_buffer(device, host_buffer, usage);
                if out_buffer != 0 {
                    mem().write_u64(out_buffer, host_buffer);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyBuffer" => handler!(|uc, args| {
            let (device, buffer, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::forget_buffer(device, buffer);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyBuffer");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, buffer, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkBindBufferMemory" => handler!(|uc, args| {
            let (device, buffer, memory_handle, offset) =
                (handles::host_handle(args.u32()), args.u64(), args.u64(), args.u64());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkBindBufferMemory");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64, u64, u64) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, buffer, memory_handle, offset) };
            if result >= 0 {
                vk_memory::note_buffer_bound(device, buffer, memory_handle);
            }
            Ret::U32(result as u32)
        }),
        "vkBindBufferMemory2" => handler!(|uc, args| {
            let (device, count, infos_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkBindBufferMemory2");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let valid_infos = guest_range_mapped(infos_guest, count as usize, SIZE32_VK_BIND_BUFFER_MEMORY_INFO);
            let host_infos = if valid_infos {
                let table = arena.alloc(
                    count as usize * SIZE64_VK_BIND_BUFFER_MEMORY_INFO,
                    ALIGN64_VK_BIND_BUFFER_MEMORY_INFO,
                );
                for i in 0..count as usize {
                    write_vk_bind_buffer_memory_info_to_host(
                        &mut arena,
                        infos_guest + (i * SIZE32_VK_BIND_BUFFER_MEMORY_INFO) as u32,
                        unsafe { table.add(i * SIZE64_VK_BIND_BUFFER_MEMORY_INFO) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let function: unsafe extern "C" fn(usize, u32, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, count, host_infos) };
            if result >= 0 && valid_infos {
                let memory = mem();
                for i in 0..count as usize {
                    let base = infos_guest + (i * SIZE32_VK_BIND_BUFFER_MEMORY_INFO) as u32;
                    vk_memory::note_buffer_bound(device, memory.read_u64(base + 8), memory.read_u64(base + 16));
                }
            }
            Ret::U32(result as u32)
        }),
        "vkCreateImage" => handler!(|uc, args| {
            let (device, create_info, _allocator, out_image) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateImage");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let usage = if create_info != 0 {
                mem().read_u32(create_info + 48)
            } else {
                0
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_image_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_image: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_image) };
            if result >= 0 {
                vk_memory::record_image(device, host_image, usage);
                if out_image != 0 {
                    mem().write_u64(out_image, host_image);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyImage" => handler!(|uc, args| {
            let (device, image, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::forget_image(device, image);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyImage");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, image, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkBindImageMemory" => handler!(|uc, args| {
            let (device, image, memory_handle, offset) =
                (handles::host_handle(args.u32()), args.u64(), args.u64(), args.u64());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkBindImageMemory");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64, u64, u64) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, image, memory_handle, offset) };
            if result >= 0 {
                vk_memory::note_image_bound(device, image, memory_handle);
            }
            Ret::U32(result as u32)
        }),
        "vkBindImageMemory2" => handler!(|uc, args| {
            let (device, count, infos_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkBindImageMemory2");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let valid_infos = guest_range_mapped(infos_guest, count as usize, SIZE32_VK_BIND_IMAGE_MEMORY_INFO);
            let host_infos = if valid_infos {
                let table = arena.alloc(
                    count as usize * SIZE64_VK_BIND_IMAGE_MEMORY_INFO,
                    ALIGN64_VK_BIND_IMAGE_MEMORY_INFO,
                );
                for i in 0..count as usize {
                    write_vk_bind_image_memory_info_to_host(
                        &mut arena,
                        infos_guest + (i * SIZE32_VK_BIND_IMAGE_MEMORY_INFO) as u32,
                        unsafe { table.add(i * SIZE64_VK_BIND_IMAGE_MEMORY_INFO) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let function: unsafe extern "C" fn(usize, u32, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, count, host_infos) };
            if result >= 0 && valid_infos {
                let memory = mem();
                for i in 0..count as usize {
                    let base = infos_guest + (i * SIZE32_VK_BIND_IMAGE_MEMORY_INFO) as u32;
                    vk_memory::note_image_bound(device, memory.read_u64(base + 8), memory.read_u64(base + 16));
                }
            }
            Ret::U32(result as u32)
        }),
        _ => None,
    }
}

/// Records GPU-writable backing allocations referenced by a `vkQueueBindSparse` batch.
pub(super) fn record_sparse_binds(device: usize, binds_guest: u32, count: usize) {
    if device == 0 || !guest_range_mapped(binds_guest, count, SIZE32_VK_BIND_SPARSE_INFO) {
        return;
    }
    let memory = mem();
    for i in 0..count {
        let info = binds_guest + (i * SIZE32_VK_BIND_SPARSE_INFO) as u32;
        let buffer_count = memory.read_u32(info + 16) as usize;
        let buffer_binds = memory.read_u32(info + 20);
        if guest_range_mapped(buffer_binds, buffer_count, SIZE32_VK_SPARSE_BUFFER_MEMORY_BIND_INFO) {
            for j in 0..buffer_count {
                let entry = buffer_binds + (j * SIZE32_VK_SPARSE_BUFFER_MEMORY_BIND_INFO) as u32;
                let buffer = memory.read_u64(entry);
                let sub_count = memory.read_u32(entry + 8) as usize;
                let sub_binds = memory.read_u32(entry + 12);
                if guest_range_mapped(sub_binds, sub_count, SIZE32_VK_SPARSE_MEMORY_BIND) {
                    for sub in 0..sub_count {
                        let bind = sub_binds + (sub * SIZE32_VK_SPARSE_MEMORY_BIND) as u32;
                        vk_memory::note_buffer_bound(device, buffer, memory.read_u64(bind + 16));
                    }
                }
            }
        }
        let opaque_count = memory.read_u32(info + 24) as usize;
        let opaque_binds = memory.read_u32(info + 28);
        if guest_range_mapped(
            opaque_binds,
            opaque_count,
            SIZE32_VK_SPARSE_IMAGE_OPAQUE_MEMORY_BIND_INFO,
        ) {
            for j in 0..opaque_count {
                let entry = opaque_binds + (j * SIZE32_VK_SPARSE_IMAGE_OPAQUE_MEMORY_BIND_INFO) as u32;
                let image = memory.read_u64(entry);
                let sub_count = memory.read_u32(entry + 8) as usize;
                let sub_binds = memory.read_u32(entry + 12);
                if guest_range_mapped(sub_binds, sub_count, SIZE32_VK_SPARSE_MEMORY_BIND) {
                    for sub in 0..sub_count {
                        let bind = sub_binds + (sub * SIZE32_VK_SPARSE_MEMORY_BIND) as u32;
                        vk_memory::note_image_bound(device, image, memory.read_u64(bind + 16));
                    }
                }
            }
        }
        let image_count = memory.read_u32(info + 32) as usize;
        let image_binds = memory.read_u32(info + 36);
        if guest_range_mapped(image_binds, image_count, SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND_INFO) {
            for j in 0..image_count {
                let entry = image_binds + (j * SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND_INFO) as u32;
                let image = memory.read_u64(entry);
                let sub_count = memory.read_u32(entry + 8) as usize;
                let sub_binds = memory.read_u32(entry + 12);
                if guest_range_mapped(sub_binds, sub_count, SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND) {
                    for sub in 0..sub_count {
                        let bind = sub_binds + (sub * SIZE32_VK_SPARSE_IMAGE_MEMORY_BIND) as u32;
                        vk_memory::note_image_bound(device, image, memory.read_u64(bind + 40));
                    }
                }
            }
        }
    }
}

fn read_guest_memory_ranges(ranges_guest: u32, count: usize) -> Vec<(u64, u64, u64)> {
    if !guest_range_mapped(ranges_guest, count, SIZE32_VK_MAPPED_MEMORY_RANGE) {
        return Vec::new();
    }
    let memory = mem();
    (0..count)
        .map(|i| {
            let base = ranges_guest + (i * SIZE32_VK_MAPPED_MEMORY_RANGE) as u32;
            (
                memory.read_u64(base + 8),
                memory.read_u64(base + 16),
                memory.read_u64(base + 24),
            )
        })
        .collect()
}

fn marshal_memory_ranges(arena: &mut MarshalArena, ranges_guest: u32, count: usize) -> *const c_void {
    if !guest_range_mapped(ranges_guest, count, SIZE32_VK_MAPPED_MEMORY_RANGE) {
        return std::ptr::null();
    }
    let table = arena.alloc(count * SIZE64_VK_MAPPED_MEMORY_RANGE, ALIGN64_VK_MAPPED_MEMORY_RANGE);
    for i in 0..count {
        write_vk_mapped_memory_range_to_host(
            arena,
            ranges_guest + (i * SIZE32_VK_MAPPED_MEMORY_RANGE) as u32,
            unsafe { table.add(i * SIZE64_VK_MAPPED_MEMORY_RANGE) },
        );
    }
    table as *const c_void
}

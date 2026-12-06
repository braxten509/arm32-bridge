//! Hand-written Vulkan command-buffer transfer and fence-lifecycle handlers.
//!
//! Used by `super::handler` alongside `super::special`, `super::special_memory`, and
//! `super::special_data`. Uses `super::{guest_range_mapped, handles, host_symbol, memory,
//! MarshalArena}`, `super::super::vulkan_generated`, and `crate::engine::runtime`.
//!
//! Intercepts buffer-writing transfer/query commands (`vkCmdCopyBuffer`,
//! `vkCmdCopyImageToBuffer`, `vkCmdFillBuffer`, `vkCmdCopyQueryPoolResults`) and secondary
//! execution (`vkCmdExecuteCommands`).
//!
//! Also intercepts command-buffer/pool resets (`vkBeginCommandBuffer`, `vkResetCommandBuffer`,
//! `vkResetCommandPool`) and fence resets/destroys (`vkResetFences`, `vkDestroyFence`) so
//! coherent shadow readback only scans ranges the GPU actually writes.
//!
//! Main parts, in order: ABI field-offset constants, `handler()` dispatch, and submit
//! command-buffer extraction helper.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::vulkan_generated::{
    marshal_vk_command_buffer_begin_info_in, write_vk_buffer_copy_to_host, write_vk_buffer_image_copy_to_host,
    SIZE32_VK_BUFFER_COPY, SIZE32_VK_BUFFER_IMAGE_COPY, SIZE32_VK_SUBMIT_INFO,
};
use super::memory_tracking::VK_WHOLE_SIZE;
use super::{
    guest_range_mapped, handles, host_symbol, memory as vk_memory, MarshalArena, VK_ERROR_EXTENSION_NOT_PRESENT,
};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

/// 32-bit `VkBufferCopy` field offsets (`dstOffset`, `size`).
const OFFSET_BUFFER_COPY_DESTINATION_OFFSET: u32 = 8;
const OFFSET_BUFFER_COPY_SIZE: u32 = 16;
/// 32-bit `VkSubmitInfo` field offsets (`commandBufferCount`, `pCommandBuffers`).
const OFFSET_SUBMIT_COMMAND_BUFFER_COUNT: u32 = 20;
const OFFSET_SUBMIT_COMMAND_BUFFERS: u32 = 24;

/// Dispatches command-buffer transfer tracking, command resets, and fence resets/destroys.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "vkBeginCommandBuffer" => handler!(|uc, args| {
            let (command_buffer, begin_info_guest) = (handles::host_handle(args.u32()), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkBeginCommandBuffer");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_command_buffer_begin_info_in(&mut arena, begin_info_guest) as *const c_void;
            let function: unsafe extern "C" fn(usize, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(command_buffer, host_info) };
            if result >= 0 {
                vk_memory::clear_command_buffers(&[command_buffer]);
            }
            Ret::U32(result as u32)
        }),
        "vkResetCommandBuffer" => handler!(|uc, args| {
            let (command_buffer, flags) = (handles::host_handle(args.u32()), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkResetCommandBuffer");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u32) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(command_buffer, flags) };
            if result >= 0 {
                vk_memory::clear_command_buffers(&[command_buffer]);
            }
            Ret::U32(result as u32)
        }),
        "vkResetCommandPool" => handler!(|uc, args| {
            let (device, pool, flags) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkResetCommandPool");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64, u32) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, pool, flags) };
            if result >= 0 {
                let pool_buffers = handles::command_buffers_in_pool(device, pool);
                vk_memory::clear_command_buffers(&pool_buffers);
            }
            Ret::U32(result as u32)
        }),
        "vkCmdCopyBuffer" => handler!(|uc, args| {
            let (command_buffer, source_buffer, destination_buffer, region_count, regions_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u64(),
                args.u32(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdCopyBuffer");
            if raw == 0 {
                return Ret::Void;
            }
            let count = region_count as usize;
            let valid_regions = guest_range_mapped(regions_guest, count, SIZE32_VK_BUFFER_COPY);
            let mut arena = MarshalArena::new();
            let host_regions = if valid_regions {
                let table = arena.alloc(count * SIZE32_VK_BUFFER_COPY, 8);
                for i in 0..count {
                    write_vk_buffer_copy_to_host(
                        &mut arena,
                        regions_guest + (i * SIZE32_VK_BUFFER_COPY) as u32,
                        unsafe { table.add(i * SIZE32_VK_BUFFER_COPY) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let function: unsafe extern "C" fn(usize, u64, u64, u32, *const c_void) =
                unsafe { std::mem::transmute(raw) };
            unsafe {
                function(
                    command_buffer,
                    source_buffer,
                    destination_buffer,
                    region_count,
                    host_regions,
                )
            };
            if valid_regions {
                let memory = mem();
                for i in 0..count {
                    let base = regions_guest + (i * SIZE32_VK_BUFFER_COPY) as u32;
                    let destination_offset = memory.read_u64(base + OFFSET_BUFFER_COPY_DESTINATION_OFFSET);
                    let copy_size = memory.read_u64(base + OFFSET_BUFFER_COPY_SIZE);
                    vk_memory::record_command_buffer_write(
                        command_buffer,
                        destination_buffer,
                        destination_offset,
                        copy_size,
                    );
                }
            }
            Ret::Void
        }),
        "vkCmdCopyImageToBuffer" => handler!(|uc, args| {
            let (command_buffer, source_image, source_layout, destination_buffer, region_count, regions_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u32(),
                args.u64(),
                args.u32(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdCopyImageToBuffer");
            if raw == 0 {
                return Ret::Void;
            }
            let count = region_count as usize;
            let valid_regions = guest_range_mapped(regions_guest, count, SIZE32_VK_BUFFER_IMAGE_COPY);
            let mut arena = MarshalArena::new();
            let host_regions = if valid_regions {
                let table = arena.alloc(count * SIZE32_VK_BUFFER_IMAGE_COPY, 8);
                for i in 0..count {
                    write_vk_buffer_image_copy_to_host(
                        &mut arena,
                        regions_guest + (i * SIZE32_VK_BUFFER_IMAGE_COPY) as u32,
                        unsafe { table.add(i * SIZE32_VK_BUFFER_IMAGE_COPY) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let function: unsafe extern "C" fn(usize, u64, u32, u64, u32, *const c_void) =
                unsafe { std::mem::transmute(raw) };
            unsafe {
                function(
                    command_buffer,
                    source_image,
                    source_layout,
                    destination_buffer,
                    region_count,
                    host_regions,
                );
            }
            if valid_regions && count > 0 {
                let memory = mem();
                let mut minimum_offset = u64::MAX;
                for i in 0..count {
                    let base = regions_guest + (i * SIZE32_VK_BUFFER_IMAGE_COPY) as u32;
                    minimum_offset = minimum_offset.min(memory.read_u64(base));
                }
                vk_memory::record_command_buffer_write(
                    command_buffer,
                    destination_buffer,
                    minimum_offset,
                    VK_WHOLE_SIZE,
                );
            }
            Ret::Void
        }),
        "vkCmdFillBuffer" => handler!(|uc, args| {
            let (command_buffer, destination_buffer, destination_offset, size, data) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdFillBuffer");
            if raw == 0 {
                return Ret::Void;
            }
            let function: unsafe extern "C" fn(usize, u64, u64, u64, u32) = unsafe { std::mem::transmute(raw) };
            unsafe { function(command_buffer, destination_buffer, destination_offset, size, data) };
            vk_memory::record_command_buffer_write(command_buffer, destination_buffer, destination_offset, size);
            Ret::Void
        }),
        "vkCmdCopyQueryPoolResults" => handler!(|uc, args| {
            let (
                command_buffer,
                query_pool,
                first_query,
                query_count,
                destination_buffer,
                destination_offset,
                stride,
                flags,
            ) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u32(),
                args.u32(),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdCopyQueryPoolResults");
            if raw == 0 {
                return Ret::Void;
            }
            let function: unsafe extern "C" fn(usize, u64, u32, u32, u64, u64, u64, u32) =
                unsafe { std::mem::transmute(raw) };
            unsafe {
                function(
                    command_buffer,
                    query_pool,
                    first_query,
                    query_count,
                    destination_buffer,
                    destination_offset,
                    stride,
                    flags,
                );
            }
            if query_count > 0 {
                // With `query_count == 1` or `stride == 0`, pipeline-statistics queries can legally
                // return more than 16 bytes; track through the end of the destination buffer.
                let write_size = if query_count == 1 || stride == 0 {
                    VK_WHOLE_SIZE
                } else {
                    u64::from(query_count).saturating_mul(stride)
                };
                vk_memory::record_command_buffer_write(
                    command_buffer,
                    destination_buffer,
                    destination_offset,
                    write_size,
                );
            }
            Ret::Void
        }),
        "vkCmdExecuteCommands" => handler!(|uc, args| {
            let (command_buffer, count_u32, buffers_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdExecuteCommands");
            if raw == 0 {
                return Ret::Void;
            }
            let count = count_u32 as usize;
            let host_buffers: Vec<usize> = if guest_range_mapped(buffers_guest, count, 4) {
                let memory = mem();
                (0..count)
                    .map(|index| handles::host_handle(memory.read_u32(buffers_guest + (index * 4) as u32)))
                    .collect()
            } else {
                Vec::new()
            };
            let pointer = if host_buffers.is_empty() {
                std::ptr::null()
            } else {
                host_buffers.as_ptr() as *const c_void
            };
            let function: unsafe extern "C" fn(usize, u32, *const c_void) = unsafe { std::mem::transmute(raw) };
            unsafe { function(command_buffer, count_u32, pointer) };
            if !host_buffers.is_empty() {
                vk_memory::record_command_buffer_children(command_buffer, &host_buffers);
            }
            Ret::Void
        }),
        "vkResetFences" => handler!(|uc, args| {
            let (device, count_u32, fences_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkResetFences");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let count = count_u32 as usize;
            let host_fences: Vec<u64> = if guest_range_mapped(fences_guest, count, 8) {
                let memory = mem();
                (0..count)
                    .map(|index| memory.read_u64(fences_guest + (index * 8) as u32))
                    .collect()
            } else {
                Vec::new()
            };
            let pointer = if host_fences.is_empty() {
                std::ptr::null()
            } else {
                host_fences.as_ptr() as *const c_void
            };
            let function: unsafe extern "C" fn(usize, u32, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, count_u32, pointer) };
            if result >= 0 {
                vk_memory::forget_fences(device, &host_fences);
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyFence" => handler!(|uc, args| {
            let (device, fence, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::forget_fences(device, &[fence]);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyFence");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, fence, std::ptr::null()) };
            }
            Ret::Void
        }),
        _ => None,
    }
}

/// Reads all host `VkCommandBuffer` handles referenced across a guest `VkSubmitInfo` array.
pub(super) fn collect_submitted_command_buffers(submits_guest: u32, submit_count: usize) -> Vec<usize> {
    if !guest_range_mapped(submits_guest, submit_count, SIZE32_VK_SUBMIT_INFO) {
        return Vec::new();
    }
    let memory = mem();
    let mut command_buffers = Vec::new();
    for i in 0..submit_count {
        let info = submits_guest + (i * SIZE32_VK_SUBMIT_INFO) as u32;
        let buffer_count = memory.read_u32(info + OFFSET_SUBMIT_COMMAND_BUFFER_COUNT) as usize;
        let buffers_guest = memory.read_u32(info + OFFSET_SUBMIT_COMMAND_BUFFERS);
        if guest_range_mapped(buffers_guest, buffer_count, 4) {
            command_buffers.reserve(buffer_count);
            for j in 0..buffer_count {
                let host = handles::host_handle(memory.read_u32(buffers_guest + (j * 4) as u32));
                if host != 0 {
                    command_buffers.push(host);
                }
            }
        }
    }
    command_buffers
}

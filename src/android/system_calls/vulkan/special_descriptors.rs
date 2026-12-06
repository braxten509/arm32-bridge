//! Hand-written Vulkan buffer-view and descriptor-set tracking handlers.
//!
//! Used by `super::handler` alongside `super::special`, `super::special_memory`,
//! `super::special_commands`, and `super::special_data`. Uses `super::{guest_range_mapped,
//! handles, host_symbol, memory, MarshalArena}`, `super::super::vulkan_generated`, and
//! `crate::engine::runtime`.
//!
//! Intercepts `vkCreateBufferView`, `vkDestroyBufferView`, `vkAllocateDescriptorSets`,
//! `vkFreeDescriptorSets`, `vkResetDescriptorPool`, `vkDestroyDescriptorPool`,
//! `vkUpdateDescriptorSets`, and `vkCmdBindDescriptorSets` so `STORAGE_BUFFER`-flagged upload
//! pools are only scanned on fence wait when bound into submitted descriptor sets.
//!
//! Main parts, in order: ABI field-offset constants, `handler()` dispatch, and descriptor-update
//! reader helpers.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::vulkan_generated::{
    marshal_vk_buffer_view_create_info_in, marshal_vk_descriptor_set_allocate_info_in,
    write_vk_copy_descriptor_set_to_host, write_vk_write_descriptor_set_to_host, SIZE32_VK_COPY_DESCRIPTOR_SET,
    SIZE32_VK_DESCRIPTOR_BUFFER_INFO, SIZE32_VK_WRITE_DESCRIPTOR_SET, SIZE64_VK_COPY_DESCRIPTOR_SET,
    SIZE64_VK_WRITE_DESCRIPTOR_SET,
};
use super::memory_tracking::{
    VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC,
    VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER,
};
use super::{
    guest_range_mapped, handles, host_symbol, memory as vk_memory, MarshalArena, VK_ERROR_EXTENSION_NOT_PRESENT,
    VK_ERROR_OUT_OF_HOST_MEMORY,
};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

const OFFSET_BUFFER_VIEW_BUFFER: u32 = 16;
const OFFSET_BUFFER_VIEW_OFFSET: u32 = 32;
const OFFSET_BUFFER_VIEW_RANGE: u32 = 40;
const OFFSET_ALLOCATE_DESCRIPTOR_POOL: u32 = 8;
const OFFSET_ALLOCATE_DESCRIPTOR_SET_COUNT: u32 = 16;
const OFFSET_WRITE_DESTINATION_SET: u32 = 8;
const OFFSET_WRITE_DESTINATION_BINDING: u32 = 16;
const OFFSET_WRITE_DESTINATION_ARRAY_ELEMENT: u32 = 20;
const OFFSET_WRITE_DESCRIPTOR_COUNT: u32 = 24;
const OFFSET_WRITE_DESCRIPTOR_TYPE: u32 = 28;
const OFFSET_WRITE_BUFFER_INFO: u32 = 36;
const OFFSET_WRITE_TEXEL_BUFFER_VIEW: u32 = 40;
const OFFSET_BUFFER_INFO_OFFSET: u32 = 8;
const OFFSET_BUFFER_INFO_RANGE: u32 = 16;
const OFFSET_COPY_SOURCE_SET: u32 = 8;
const OFFSET_COPY_SOURCE_BINDING: u32 = 16;
const OFFSET_COPY_SOURCE_ARRAY_ELEMENT: u32 = 20;
const OFFSET_COPY_DESTINATION_SET: u32 = 24;
const OFFSET_COPY_DESTINATION_BINDING: u32 = 32;
const OFFSET_COPY_DESTINATION_ARRAY_ELEMENT: u32 = 36;
const OFFSET_COPY_DESCRIPTOR_COUNT: u32 = 40;

/// Dispatches buffer-view and descriptor-set lifecycle, update, and bind commands.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "vkCreateBufferView" => handler!(|uc, args| {
            let (device, create_info, _allocator, out_view) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateBufferView");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let (buffer, offset, range) = if create_info != 0 {
                let memory = mem();
                (
                    memory.read_u64(create_info + OFFSET_BUFFER_VIEW_BUFFER),
                    memory.read_u64(create_info + OFFSET_BUFFER_VIEW_OFFSET),
                    memory.read_u64(create_info + OFFSET_BUFFER_VIEW_RANGE),
                )
            } else {
                (0, 0, 0)
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_buffer_view_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_view: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_view) };
            if result >= 0 {
                vk_memory::with_tracker(|tracker| {
                    tracker
                        .descriptors_mut()
                        .record_buffer_view(device, host_view, buffer, offset, range);
                });
                if out_view != 0 {
                    mem().write_u64(out_view, host_view);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyBufferView" => handler!(|uc, args| {
            let (device, view, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::with_tracker(|tracker| tracker.descriptors_mut().forget_buffer_view(device, view));
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyBufferView");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, view, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkAllocateDescriptorSets" => handler!(|uc, args| {
            let (device, allocate_info, out_sets) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkAllocateDescriptorSets");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let (pool, requested) = if allocate_info != 0 {
                (
                    memory.read_u64(allocate_info + OFFSET_ALLOCATE_DESCRIPTOR_POOL),
                    memory.read_u32(allocate_info + OFFSET_ALLOCATE_DESCRIPTOR_SET_COUNT) as usize,
                )
            } else {
                (0, 0)
            };
            let capacity = if out_sets == 0 || requested == 0 {
                0
            } else if guest_range_mapped(out_sets, requested, 8) {
                requested
            } else {
                return Ret::U32(VK_ERROR_OUT_OF_HOST_MEMORY as u32);
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_descriptor_set_allocate_info_in(&mut arena, allocate_info) as *const c_void;
            let mut host_sets = vec![0u64; capacity];
            let sets_pointer = if out_sets == 0 || capacity == 0 {
                std::ptr::null_mut()
            } else {
                host_sets.as_mut_ptr()
            };
            let function: unsafe extern "C" fn(usize, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, sets_pointer) };
            if result >= 0 && out_sets != 0 && capacity > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(host_sets.as_ptr().cast::<u8>(), memory.host(out_sets), capacity * 8);
                }
                vk_memory::with_tracker(|tracker| {
                    tracker
                        .descriptors_mut()
                        .register_descriptor_sets(device, pool, &host_sets);
                });
            }
            Ret::U32(result as u32)
        }),
        "vkFreeDescriptorSets" => handler!(|uc, args| {
            let (device, pool, count_u32, sets_guest) =
                (handles::host_handle(args.u32()), args.u64(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkFreeDescriptorSets");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let count = count_u32 as usize;
            let host_sets: Vec<u64> = if guest_range_mapped(sets_guest, count, 8) {
                let memory = mem();
                (0..count)
                    .map(|index| memory.read_u64(sets_guest + (index * 8) as u32))
                    .collect()
            } else {
                Vec::new()
            };
            let pointer = if host_sets.is_empty() {
                std::ptr::null()
            } else {
                host_sets.as_ptr() as *const c_void
            };
            let function: unsafe extern "C" fn(usize, u64, u32, *const c_void) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, pool, count_u32, pointer) };
            if result >= 0 {
                vk_memory::with_tracker(|tracker| {
                    tracker
                        .descriptors_mut()
                        .forget_descriptor_sets(device, pool, &host_sets);
                });
            }
            Ret::U32(result as u32)
        }),
        "vkResetDescriptorPool" => handler!(|uc, args| {
            let (device, pool, flags) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkResetDescriptorPool");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64, u32) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, pool, flags) };
            if result >= 0 {
                vk_memory::with_tracker(|tracker| tracker.descriptors_mut().reset_descriptor_pool(device, pool, false));
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyDescriptorPool" => handler!(|uc, args| {
            let (device, pool, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            vk_memory::with_tracker(|tracker| tracker.descriptors_mut().reset_descriptor_pool(device, pool, true));
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyDescriptorPool");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, pool, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkUpdateDescriptorSets" => handler!(|uc, args| {
            let (device, write_count, writes_guest, copy_count, copies_guest) = (
                handles::host_handle(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkUpdateDescriptorSets");
            if raw == 0 {
                return Ret::Void;
            }
            let mut arena = MarshalArena::new();
            let valid_writes = guest_range_mapped(writes_guest, write_count as usize, SIZE32_VK_WRITE_DESCRIPTOR_SET);
            let host_writes = if valid_writes {
                let table = arena.alloc(write_count as usize * SIZE64_VK_WRITE_DESCRIPTOR_SET, 8);
                for i in 0..write_count as usize {
                    write_vk_write_descriptor_set_to_host(
                        &mut arena,
                        writes_guest + (i * SIZE32_VK_WRITE_DESCRIPTOR_SET) as u32,
                        unsafe { table.add(i * SIZE64_VK_WRITE_DESCRIPTOR_SET) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let valid_copies = guest_range_mapped(copies_guest, copy_count as usize, SIZE32_VK_COPY_DESCRIPTOR_SET);
            let host_copies = if valid_copies {
                let table = arena.alloc(copy_count as usize * SIZE64_VK_COPY_DESCRIPTOR_SET, 8);
                for i in 0..copy_count as usize {
                    write_vk_copy_descriptor_set_to_host(
                        &mut arena,
                        copies_guest + (i * SIZE32_VK_COPY_DESCRIPTOR_SET) as u32,
                        unsafe { table.add(i * SIZE64_VK_COPY_DESCRIPTOR_SET) },
                    );
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let function: unsafe extern "C" fn(usize, u32, *const c_void, u32, *const c_void) =
                unsafe { std::mem::transmute(raw) };
            unsafe { function(device, write_count, host_writes, copy_count, host_copies) };
            if valid_writes {
                record_descriptor_writes(device, writes_guest, write_count as usize);
            }
            if valid_copies {
                record_descriptor_copies(device, copies_guest, copy_count as usize);
            }
            Ret::Void
        }),
        "vkCmdBindDescriptorSets" => handler!(|uc, args| {
            let (
                command_buffer,
                bind_point,
                layout_handle,
                first_set,
                set_count_u32,
                sets_guest,
                dynamic_count_u32,
                dynamic_offsets_guest,
            ) = (
                handles::host_handle(args.u32()),
                args.u32(),
                args.u64(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdBindDescriptorSets");
            if raw == 0 {
                return Ret::Void;
            }
            let memory = mem();
            let set_count = set_count_u32 as usize;
            let host_sets: Vec<u64> = if guest_range_mapped(sets_guest, set_count, 8) {
                (0..set_count)
                    .map(|index| memory.read_u64(sets_guest + (index * 8) as u32))
                    .collect()
            } else {
                Vec::new()
            };
            let dynamic_count = dynamic_count_u32 as usize;
            let mut arena = MarshalArena::new();
            let host_offsets = if guest_range_mapped(dynamic_offsets_guest, dynamic_count, 4) {
                let table = arena.alloc(dynamic_count * 4, 4);
                unsafe {
                    std::ptr::copy_nonoverlapping(memory.host(dynamic_offsets_guest), table, dynamic_count * 4);
                }
                table as *const c_void
            } else {
                std::ptr::null()
            };
            let sets_pointer = if host_sets.is_empty() {
                std::ptr::null()
            } else {
                host_sets.as_ptr() as *const c_void
            };
            let function: unsafe extern "C" fn(usize, u32, u64, u32, u32, *const c_void, u32, *const c_void) =
                unsafe { std::mem::transmute(raw) };
            unsafe {
                function(
                    command_buffer,
                    bind_point,
                    layout_handle,
                    first_set,
                    set_count_u32,
                    sets_pointer,
                    dynamic_count_u32,
                    host_offsets,
                );
            }
            if !host_sets.is_empty() {
                vk_memory::with_tracker(|tracker| {
                    tracker.record_command_buffer_descriptor_sets(command_buffer, &host_sets)
                });
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn record_descriptor_writes(device: usize, writes_guest: u32, count: usize) {
    let memory = mem();
    vk_memory::with_tracker(|tracker| {
        for i in 0..count {
            let base = writes_guest + (i * SIZE32_VK_WRITE_DESCRIPTOR_SET) as u32;
            let destination_set = memory.read_u64(base + OFFSET_WRITE_DESTINATION_SET);
            let destination_binding = memory.read_u32(base + OFFSET_WRITE_DESTINATION_BINDING);
            let destination_array_element = memory.read_u32(base + OFFSET_WRITE_DESTINATION_ARRAY_ELEMENT);
            let descriptor_count = memory.read_u32(base + OFFSET_WRITE_DESCRIPTOR_COUNT) as usize;
            let descriptor_type = memory.read_u32(base + OFFSET_WRITE_DESCRIPTOR_TYPE);
            let multi_element_write = descriptor_count > 1;
            if descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER
                || descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC
            {
                let dynamic = descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC;
                let buffer_infos_guest = memory.read_u32(base + OFFSET_WRITE_BUFFER_INFO);
                if guest_range_mapped(buffer_infos_guest, descriptor_count, SIZE32_VK_DESCRIPTOR_BUFFER_INFO) {
                    for j in 0..descriptor_count {
                        let info = buffer_infos_guest + (j * SIZE32_VK_DESCRIPTOR_BUFFER_INFO) as u32;
                        tracker.descriptors_mut().set_storage_buffer_slot(
                            device,
                            destination_set,
                            destination_binding,
                            destination_array_element.saturating_add(j as u32),
                            memory.read_u64(info),
                            memory.read_u64(info + OFFSET_BUFFER_INFO_OFFSET),
                            memory.read_u64(info + OFFSET_BUFFER_INFO_RANGE),
                            dynamic,
                            multi_element_write,
                        );
                    }
                }
            } else if descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER {
                let views_guest = memory.read_u32(base + OFFSET_WRITE_TEXEL_BUFFER_VIEW);
                if guest_range_mapped(views_guest, descriptor_count, 8) {
                    for j in 0..descriptor_count {
                        let view = memory.read_u64(views_guest + (j * 8) as u32);
                        tracker.descriptors_mut().set_storage_texel_slot(
                            device,
                            destination_set,
                            destination_binding,
                            destination_array_element.saturating_add(j as u32),
                            view,
                            multi_element_write,
                        );
                    }
                }
            } else {
                for j in 0..descriptor_count {
                    tracker.descriptors_mut().clear_slot(
                        device,
                        destination_set,
                        destination_binding,
                        destination_array_element.saturating_add(j as u32),
                    );
                }
            }
        }
    });
}

fn record_descriptor_copies(device: usize, copies_guest: u32, count: usize) {
    let memory = mem();
    vk_memory::with_tracker(|tracker| {
        for i in 0..count {
            let base = copies_guest + (i * SIZE32_VK_COPY_DESCRIPTOR_SET) as u32;
            tracker.descriptors_mut().copy_slots(
                device,
                memory.read_u64(base + OFFSET_COPY_SOURCE_SET),
                memory.read_u32(base + OFFSET_COPY_SOURCE_BINDING),
                memory.read_u32(base + OFFSET_COPY_SOURCE_ARRAY_ELEMENT),
                memory.read_u64(base + OFFSET_COPY_DESTINATION_SET),
                memory.read_u32(base + OFFSET_COPY_DESTINATION_BINDING),
                memory.read_u32(base + OFFSET_COPY_DESTINATION_ARRAY_ELEMENT),
                memory.read_u32(base + OFFSET_COPY_DESCRIPTOR_COUNT),
            );
        }
    });
}

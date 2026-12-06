//! Hand-written Vulkan raw-data, descriptor-template, AHardwareBuffer, and VFP float handlers.
//!
//! Used by `super::handler` alongside `super::special` and `super::special_memory`. Uses
//! `super::{guest_range_mapped, handles, host_symbol, host_symbol_for_device, read_vfp_f32,
//! MarshalArena}`, `super::super::vulkan_generated`, and `crate::engine::runtime`.
//!
//! Covers `size_t`/`void*` data commands (`vkGetPipelineCacheData`, `vkGetQueryPoolResults`,
//! `vkCmdPushConstants`, `vkCmdUpdateBuffer`), descriptor update templates,
//! `VK_ANDROID_external_memory_android_hardware_buffer`, and `pcs("aapcs-vfp")` float commands.
//!
//! Main parts, in order: query wait constant, `handler()` dispatch, and template-span helper.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::vulkan_generated::{
    marshal_vk_descriptor_update_template_create_info_in,
    marshal_vk_memory_get_android_hardware_buffer_info_android_in,
    prepare_vk_android_hardware_buffer_properties_android_out, write_pnext_outputs,
    write_vk_android_hardware_buffer_properties_android_from_host, OutputLink,
    SIZE32_VK_DESCRIPTOR_UPDATE_TEMPLATE_ENTRY,
};
use super::handles::{DescriptorTemplateEntry, DescriptorTemplateInfo};
use super::memory_tracking::{
    VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC,
    VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER,
};
use super::{
    guest_range_mapped, handles, host_symbol, host_symbol_for_device, memory as vk_memory, read_vfp_f32, MarshalArena,
    VK_ERROR_EXTENSION_NOT_PRESENT,
};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const VK_QUERY_RESULT_WAIT_BIT: u32 = 0x0000_0002;
const VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER: u32 = 4;
const OFFSET_TEMPLATE_ENTRY_COUNT: u32 = 12;
const OFFSET_TEMPLATE_ENTRIES: u32 = 16;
const OFFSET_TEMPLATE_ENTRY_ARRAY_ELEMENT: u32 = 4;
const OFFSET_TEMPLATE_ENTRY_DESCRIPTOR_COUNT: u32 = 8;
const OFFSET_TEMPLATE_ENTRY_DESCRIPTOR_TYPE: u32 = 12;
const OFFSET_TEMPLATE_ENTRY_OFFSET: u32 = 16;
const OFFSET_TEMPLATE_ENTRY_STRIDE: u32 = 20;
const OFFSET_DESCRIPTOR_BUFFER_INFO_OFFSET: u32 = 8;
const OFFSET_DESCRIPTOR_BUFFER_INFO_RANGE: u32 = 16;
const SIZE_DESCRIPTOR_BUFFER_INFO: usize = 24;
const SIZE_DESCRIPTOR_TEXEL_VIEW: usize = 8;

/// Dispatches raw-data, descriptor-template, AHardwareBuffer, and VFP-float Vulkan calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "vkGetPipelineCacheData" => handler!(|uc, args| {
            let (device, cache, size_guest, data_guest) =
                (handles::host_handle(args.u32()), args.u64(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkGetPipelineCacheData");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let mut host_size: usize = if size_guest != 0 {
                memory.read_u32(size_guest) as usize
            } else {
                0
            };
            let size_pointer = if size_guest != 0 {
                &mut host_size as *mut usize
            } else {
                std::ptr::null_mut()
            };
            let function: unsafe extern "C" fn(usize, u64, *mut usize, *mut c_void) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, cache, size_pointer, memory.host_or_null(data_guest).cast()) };
            if size_guest != 0 {
                memory.write_u32(size_guest, host_size.min(u32::MAX as usize) as u32);
            }
            Ret::U32(result as u32)
        }),
        "vkGetQueryPoolResults" => handler!(|uc, args| {
            let (device, pool, first_query, query_count, data_size, data_guest, stride, flags) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u32(),
                args.u32(),
                args.u32() as usize,
                args.u32(),
                args.u64(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkGetQueryPoolResults");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let mut arena = MarshalArena::new();
            let host_data = if guest_range_mapped(data_guest, data_size, 1) {
                arena.alloc(data_size, 8)
            } else {
                std::ptr::null_mut()
            };
            let host_address = host_data as usize;
            let function: unsafe extern "C" fn(usize, u64, u32, u32, usize, *mut c_void, u64, u32) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let invoke = move || unsafe {
                function(
                    device,
                    pool,
                    first_query,
                    query_count,
                    data_size,
                    host_address as *mut c_void,
                    stride,
                    flags,
                )
            };
            let result = if (flags & VK_QUERY_RESULT_WAIT_BIT) != 0 {
                without_gil(invoke)
            } else {
                invoke()
            };
            if result >= 0 && !host_data.is_null() {
                unsafe { std::ptr::copy_nonoverlapping(host_data, memory.host(data_guest), data_size) };
            }
            Ret::U32(result as u32)
        }),
        "vkCmdPushConstants" => handler!(|uc, args| {
            let (command_buffer, layout_handle, stage_flags, offset, size, values_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdPushConstants");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, u32, u32, u32, *const c_void) =
                    unsafe { std::mem::transmute(raw) };
                unsafe {
                    function(
                        command_buffer,
                        layout_handle,
                        stage_flags,
                        offset,
                        size,
                        mem().host_or_null(values_guest).cast(),
                    )
                };
            }
            Ret::Void
        }),
        "vkCmdUpdateBuffer" => handler!(|uc, args| {
            let (command_buffer, destination, offset, size, data_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdUpdateBuffer");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, u64, u64, *const c_void) =
                    unsafe { std::mem::transmute(raw) };
                unsafe {
                    function(
                        command_buffer,
                        destination,
                        offset,
                        size,
                        mem().host_or_null(data_guest).cast(),
                    )
                };
                vk_memory::record_command_buffer_write(command_buffer, destination, offset, size);
            }
            Ret::Void
        }),
        "vkCreateDescriptorUpdateTemplate" => handler!(|uc, args| {
            let (device, create_info, _allocator, out_template) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkCreateDescriptorUpdateTemplate");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let template_info = build_template_info(create_info);
            let mut arena = MarshalArena::new();
            let host_info =
                marshal_vk_descriptor_update_template_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_template: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_template) };
            if result >= 0 {
                handles::record_template_info(device, host_template, template_info);
                if out_template != 0 {
                    mem().write_u64(out_template, host_template);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyDescriptorUpdateTemplate" => handler!(|uc, args| {
            let (device, template, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            handles::forget_template(device, template);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkDestroyDescriptorUpdateTemplate");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, template, std::ptr::null()) };
            }
            Ret::Void
        }),
        "vkUpdateDescriptorSetWithTemplate" => handler!(|uc, args| {
            let (device, descriptor_set, template, data_guest) =
                (handles::host_handle(args.u32()), args.u64(), args.u64(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkUpdateDescriptorSetWithTemplate");
            if raw == 0 {
                return Ret::Void;
            }
            let memory = mem();
            let info = handles::template_info(device, template);
            let mut arena = MarshalArena::new();
            let host_data = if data_guest == 0 {
                std::ptr::null()
            } else {
                let direct = memory.host(data_guest);
                let span = info.byte_span;
                if (direct as usize).is_multiple_of(8) || !guest_range_mapped(data_guest, span, 1) {
                    direct as *const c_void
                } else {
                    let aligned = arena.alloc(span, 8);
                    unsafe { std::ptr::copy_nonoverlapping(direct, aligned, span) };
                    aligned as *const c_void
                }
            };
            let function: unsafe extern "C" fn(usize, u64, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
            unsafe { function(device, descriptor_set, template, host_data) };
            if data_guest != 0 && !info.entries.is_empty() {
                apply_template_descriptor_updates(device, descriptor_set, data_guest, &info.entries);
            }
            Ret::Void
        }),
        "vkGetAndroidHardwareBufferPropertiesANDROID" => handler!(|uc, args| {
            let (device, buffer, properties_guest) = (
                handles::host_handle(args.u32()),
                handles::hardware_buffer_host(args.u32()),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkGetAndroidHardwareBufferPropertiesANDROID");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let mut outputs: Vec<OutputLink> = Vec::new();
            let host_properties =
                prepare_vk_android_hardware_buffer_properties_android_out(&mut arena, properties_guest, &mut outputs)
                    as *mut c_void;
            let function: unsafe extern "C" fn(usize, *const c_void, *mut c_void) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, buffer as *const c_void, host_properties) };
            if result >= 0 && !host_properties.is_null() {
                write_vk_android_hardware_buffer_properties_android_from_host(
                    host_properties as *const u8,
                    properties_guest,
                );
                write_pnext_outputs(&outputs);
            }
            Ret::U32(result as u32)
        }),
        "vkGetMemoryAndroidHardwareBufferANDROID" => handler!(|uc, args| {
            let (device, info_guest, out_buffer) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkGetMemoryAndroidHardwareBufferANDROID");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info =
                marshal_vk_memory_get_android_hardware_buffer_info_android_in(&mut arena, info_guest) as *const c_void;
            let mut host_buffer: *mut c_void = std::ptr::null_mut();
            let function: unsafe extern "C" fn(usize, *const c_void, *mut *mut c_void) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, &mut host_buffer) };
            if result >= 0 && out_buffer != 0 {
                mem().write_u32(out_buffer, handles::hardware_buffer_guest(host_buffer));
            }
            Ret::U32(result as u32)
        }),
        "vkCmdSetLineWidth" => handler!(|uc, args| {
            let command_buffer = handles::host_handle(args.u32());
            let width = read_vfp_f32(uc, 0);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdSetLineWidth");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, f32) = unsafe { std::mem::transmute(raw) };
                unsafe { function(command_buffer, width) };
            }
            Ret::Void
        }),
        "vkCmdSetDepthBias" => handler!(|uc, args| {
            let command_buffer = handles::host_handle(args.u32());
            let (constant_factor, clamp, slope_factor) =
                (read_vfp_f32(uc, 0), read_vfp_f32(uc, 1), read_vfp_f32(uc, 2));
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdSetDepthBias");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, f32, f32, f32) = unsafe { std::mem::transmute(raw) };
                unsafe { function(command_buffer, constant_factor, clamp, slope_factor) };
            }
            Ret::Void
        }),
        "vkCmdSetDepthBounds" => handler!(|uc, args| {
            let command_buffer = handles::host_handle(args.u32());
            let (minimum, maximum) = (read_vfp_f32(uc, 0), read_vfp_f32(uc, 1));
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCmdSetDepthBounds");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, f32, f32) = unsafe { std::mem::transmute(raw) };
                unsafe { function(command_buffer, minimum, maximum) };
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn build_template_info(create_info: u32) -> DescriptorTemplateInfo {
    if create_info == 0 {
        return DescriptorTemplateInfo::default();
    }
    let memory = mem();
    let count = memory.read_u32(create_info + OFFSET_TEMPLATE_ENTRY_COUNT) as usize;
    let entries_guest = memory.read_u32(create_info + OFFSET_TEMPLATE_ENTRIES);
    if !guest_range_mapped(entries_guest, count, SIZE32_VK_DESCRIPTOR_UPDATE_TEMPLATE_ENTRY) {
        return DescriptorTemplateInfo::default();
    }
    let mut max_end = 0usize;
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = entries_guest + (i * SIZE32_VK_DESCRIPTOR_UPDATE_TEMPLATE_ENTRY) as u32;
        let destination_binding = memory.read_u32(base);
        let destination_array_element = memory.read_u32(base + OFFSET_TEMPLATE_ENTRY_ARRAY_ELEMENT);
        let descriptor_count = memory.read_u32(base + OFFSET_TEMPLATE_ENTRY_DESCRIPTOR_COUNT);
        let descriptor_type = memory.read_u32(base + OFFSET_TEMPLATE_ENTRY_DESCRIPTOR_TYPE);
        let offset = memory.read_u32(base + OFFSET_TEMPLATE_ENTRY_OFFSET) as usize;
        let stride = memory.read_u32(base + OFFSET_TEMPLATE_ENTRY_STRIDE) as usize;
        if descriptor_count == 0 {
            continue;
        }
        let element_size = match descriptor_type {
            VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER | VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER => {
                SIZE_DESCRIPTOR_TEXEL_VIEW
            }
            _ => SIZE_DESCRIPTOR_BUFFER_INFO,
        };
        let end = offset
            .saturating_add((descriptor_count as usize - 1).saturating_mul(stride))
            .saturating_add(element_size);
        max_end = max_end.max(end);
        entries.push(DescriptorTemplateEntry {
            destination_binding,
            destination_array_element,
            descriptor_count,
            descriptor_type,
            offset,
            stride,
        });
    }
    DescriptorTemplateInfo {
        byte_span: max_end,
        entries,
    }
}

fn apply_template_descriptor_updates(
    device: usize,
    descriptor_set: u64,
    data_guest: u32,
    entries: &[DescriptorTemplateEntry],
) {
    let memory = mem();
    vk_memory::with_tracker(|tracker| {
        for entry in entries {
            let count = entry.descriptor_count as usize;
            let multi_element_write = count > 1;
            if entry.descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER
                || entry.descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC
            {
                let dynamic = entry.descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC;
                for j in 0..count {
                    let byte_offset = entry.offset.saturating_add(j.saturating_mul(entry.stride));
                    let Some(address) = data_guest.checked_add(byte_offset as u32) else {
                        continue;
                    };
                    if guest_range_mapped(address, 1, SIZE_DESCRIPTOR_BUFFER_INFO) {
                        tracker.descriptors_mut().set_storage_buffer_slot(
                            device,
                            descriptor_set,
                            entry.destination_binding,
                            entry.destination_array_element.saturating_add(j as u32),
                            memory.read_u64(address),
                            memory.read_u64(address + OFFSET_DESCRIPTOR_BUFFER_INFO_OFFSET),
                            memory.read_u64(address + OFFSET_DESCRIPTOR_BUFFER_INFO_RANGE),
                            dynamic,
                            multi_element_write,
                        );
                    }
                }
            } else if entry.descriptor_type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER {
                for j in 0..count {
                    let byte_offset = entry.offset.saturating_add(j.saturating_mul(entry.stride));
                    let Some(address) = data_guest.checked_add(byte_offset as u32) else {
                        continue;
                    };
                    if guest_range_mapped(address, 1, SIZE_DESCRIPTOR_TEXEL_VIEW) {
                        tracker.descriptors_mut().set_storage_texel_slot(
                            device,
                            descriptor_set,
                            entry.destination_binding,
                            entry.destination_array_element.saturating_add(j as u32),
                            memory.read_u64(address),
                            multi_element_write,
                        );
                    }
                }
            } else {
                for j in 0..count {
                    tracker.descriptors_mut().clear_slot(
                        device,
                        descriptor_set,
                        entry.destination_binding,
                        entry.destination_array_element.saturating_add(j as u32),
                    );
                }
            }
        }
    });
}

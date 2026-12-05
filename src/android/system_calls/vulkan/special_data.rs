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
use super::{
    guest_range_mapped, handles, host_symbol, host_symbol_for_device, read_vfp_f32, MarshalArena,
    VK_ERROR_EXTENSION_NOT_PRESENT,
};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const VK_QUERY_RESULT_WAIT_BIT: u32 = 0x0000_0002;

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
            let byte_span = compute_template_byte_span(create_info);
            let mut arena = MarshalArena::new();
            let host_info =
                marshal_vk_descriptor_update_template_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_template: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_template) };
            if result >= 0 {
                handles::record_template_span(device, host_template, byte_span);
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
            let mut arena = MarshalArena::new();
            let host_data = if data_guest == 0 {
                std::ptr::null()
            } else {
                let direct = memory.host(data_guest);
                let span = handles::template_span(device, template);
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

fn compute_template_byte_span(create_info: u32) -> usize {
    if create_info == 0 {
        return 0;
    }
    let memory = mem();
    let count = memory.read_u32(create_info + 12) as usize;
    let entries_guest = memory.read_u32(create_info + 16);
    if !guest_range_mapped(entries_guest, count, SIZE32_VK_DESCRIPTOR_UPDATE_TEMPLATE_ENTRY) {
        return 0;
    }
    let mut max_end = 0usize;
    for i in 0..count {
        let base = entries_guest + (i * SIZE32_VK_DESCRIPTOR_UPDATE_TEMPLATE_ENTRY) as u32;
        let descriptor_count = memory.read_u32(base + 8) as usize;
        let descriptor_type = memory.read_u32(base + 12);
        let offset = memory.read_u32(base + 16) as usize;
        let stride = memory.read_u32(base + 20) as usize;
        if descriptor_count == 0 {
            continue;
        }
        let element_size = match descriptor_type {
            4 | 5 => 8,
            _ => 24,
        };
        let end = offset
            .saturating_add((descriptor_count - 1).saturating_mul(stride))
            .saturating_add(element_size);
        max_end = max_end.max(end);
    }
    max_end
}

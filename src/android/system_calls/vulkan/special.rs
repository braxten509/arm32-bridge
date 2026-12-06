//! Hand-written Vulkan lifecycle, proc-lookup, queue submission, and swapchain present handlers.
//!
//! Used by `super::handler` for functions requiring dispatchable handle tracking, coherent shadow
//! memory synchronization, blocking GIL release, or dynamic stub generation.
//!
//! Uses `super::{handles, memory, host_symbol, host_symbol_for_device, host_symbol_for_queue,
//! host_instance_proc, host_device_proc, canonical_proc_name, MarshalArena}`, `super::super::{threads,
//! vulkan_generated}`, `crate::android::performance_hint`, and `crate::engine::runtime`.
//!
//! Main parts, in order: `handler()` dispatch covering proc lookup, instance/physical-device/device
//! lifecycle, command pools/buffers, queue submission/wait, and swapchain present/acquire.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::threads;
use super::super::vulkan_generated::{
    init_vk_physical_device_group_properties_out, marshal_vk_acquire_next_image_info_khr_in,
    marshal_vk_command_buffer_allocate_info_in, marshal_vk_command_pool_create_info_in,
    marshal_vk_device_create_info_in, marshal_vk_device_queue_info2_in, marshal_vk_instance_create_info_in,
    marshal_vk_present_info_khr_in, write_pnext_outputs, write_vk_bind_sparse_info_to_host,
    write_vk_physical_device_group_properties_from_host, write_vk_submit_info_to_host, OutputLink,
    ALIGN64_VK_BIND_SPARSE_INFO, ALIGN64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES, ALIGN64_VK_SUBMIT_INFO,
    SIZE32_VK_BIND_SPARSE_INFO, SIZE32_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES, SIZE32_VK_SUBMIT_INFO,
    SIZE64_VK_BIND_SPARSE_INFO, SIZE64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES, SIZE64_VK_SUBMIT_INFO,
};
use super::{
    canonical_proc_name, guest_range_mapped, handles, host_device_proc, host_instance_proc, host_symbol,
    host_symbol_for_device, host_symbol_for_instance, host_symbol_for_queue, memory as vk_memory, special_commands,
    special_memory, MarshalArena, VK_ERROR_EXTENSION_NOT_PRESENT,
};
use crate::android::performance_hint;
use crate::engine::runtime::{self, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

/// Dispatches lifecycle, proc-lookup, queue, and swapchain-sync Vulkan commands.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "vkGetInstanceProcAddr" => handler!(|uc, args| {
            let (instance, guest_name) = (handles::host_handle(args.u32()), args.u32());
            if guest_name == 0 {
                return Ret::U32(0);
            }
            let requested = mem().string(guest_name);
            let canonical = canonical_proc_name(&requested);
            if super::handler(canonical).is_none() {
                return Ret::U32(0);
            }
            if host_instance_proc(instance, &requested) == 0 && host_instance_proc(instance, canonical) == 0 {
                return Ret::U32(0);
            }
            Ret::U32(runtime::stub_for(canonical))
        }),
        "vkGetDeviceProcAddr" => handler!(|uc, args| {
            let (device, guest_name) = (handles::host_handle(args.u32()), args.u32());
            if device == 0 || guest_name == 0 {
                return Ret::U32(0);
            }
            let requested = mem().string(guest_name);
            let canonical = canonical_proc_name(&requested);
            if super::handler(canonical).is_none() {
                return Ret::U32(0);
            }
            if host_device_proc(device, &requested) == 0 && host_device_proc(device, canonical) == 0 {
                return Ret::U32(0);
            }
            Ret::U32(runtime::stub_for(canonical))
        }),
        "vkCreateInstance" => handler!(|uc, args| {
            let (create_info, _allocator, out_instance) = (args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateInstance");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_instance_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_instance: usize = 0;
            let function: unsafe extern "C" fn(*const c_void, *const c_void, *mut usize) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(host_info, std::ptr::null(), &mut host_instance) };
            if result >= 0 && out_instance != 0 {
                mem().write_u32(out_instance, handles::register_instance(host_instance));
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyInstance" => handler!(|uc, args| {
            let (instance, _allocator) = (handles::host_handle(args.u32()), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyInstance");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(instance, std::ptr::null()) };
            }
            let removed_physicals = handles::forget_instance(instance);
            vk_memory::forget_physical_devices(&removed_physicals);
            Ret::Void
        }),
        "vkEnumeratePhysicalDevices" => handler!(|uc, args| {
            let (instance, count_guest, devices_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkEnumeratePhysicalDevices");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let requested = if devices_guest != 0 && count_guest != 0 {
                memory.read_u32(count_guest) as usize
            } else {
                0
            };
            let capacity = if guest_range_mapped(devices_guest, requested, 4) {
                requested
            } else {
                0
            };
            let mut host_devices = vec![0usize; capacity];
            let mut dummy_device = 0usize;
            let count_pointer = memory.host_or_null(count_guest) as *mut u32;
            let devices_pointer = if devices_guest == 0 {
                std::ptr::null_mut()
            } else if capacity > 0 {
                host_devices.as_mut_ptr()
            } else {
                &mut dummy_device as *mut usize
            };
            let function: unsafe extern "C" fn(usize, *mut u32, *mut usize) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(instance, count_pointer, devices_pointer) };
            if result >= 0 && devices_guest != 0 && count_guest != 0 {
                let written = (memory.read_u32(count_guest) as usize).min(capacity);
                for (index, &physical) in host_devices[..written].iter().enumerate() {
                    let token = handles::register_physical_device(instance, physical);
                    memory.write_u32(devices_guest + (index * 4) as u32, token);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkEnumeratePhysicalDeviceGroups" => handler!(|uc, args| {
            let (instance, count_guest, groups_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_instance(&ADDRESS, instance, "vkEnumeratePhysicalDeviceGroups");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let mut arena = MarshalArena::new();
            let mut outputs: Vec<OutputLink> = Vec::new();
            let mut slot_ends: Vec<usize> = Vec::new();
            let requested = if groups_guest != 0 && count_guest != 0 {
                memory.read_u32(count_guest) as usize
            } else {
                0
            };
            let capacity = if guest_range_mapped(groups_guest, requested, SIZE32_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES) {
                requested
            } else {
                0
            };
            let host_groups = if groups_guest == 0 {
                std::ptr::null_mut()
            } else if capacity > 0 {
                let table = arena.alloc(
                    capacity * SIZE64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES,
                    ALIGN64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES,
                );
                slot_ends.reserve(capacity);
                for i in 0..capacity {
                    init_vk_physical_device_group_properties_out(
                        &mut arena,
                        groups_guest + (i * SIZE32_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES) as u32,
                        unsafe { table.add(i * SIZE64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES) },
                        &mut outputs,
                    );
                    slot_ends.push(outputs.len());
                }
                table as *mut c_void
            } else {
                arena.alloc(
                    SIZE64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES,
                    ALIGN64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES,
                ) as *mut c_void
            };
            let count_pointer = memory.host_or_null(count_guest) as *mut u32;
            let function: unsafe extern "C" fn(usize, *mut u32, *mut c_void) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(instance, count_pointer, host_groups) };
            if result >= 0 && !host_groups.is_null() && count_guest != 0 && capacity > 0 {
                let written = (memory.read_u32(count_guest) as usize).min(capacity);
                for i in 0..written {
                    let entry_host =
                        unsafe { (host_groups as *const u8).add(i * SIZE64_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES) };
                    let count = unsafe { *(entry_host.add(16) as *const u32) }.min(32) as usize;
                    for j in 0..count {
                        let physical = unsafe { *(entry_host.add(24 + j * 8) as *const usize) };
                        handles::register_physical_device(instance, physical);
                    }
                    write_vk_physical_device_group_properties_from_host(
                        entry_host,
                        groups_guest + (i * SIZE32_VK_PHYSICAL_DEVICE_GROUP_PROPERTIES) as u32,
                    );
                }
                let valid_links = if written == 0 { 0 } else { slot_ends[written - 1] };
                write_pnext_outputs(&outputs[..valid_links]);
            }
            Ret::U32(result as u32)
        }),
        "vkCreateDevice" => handler!(|uc, args| {
            let (physical, create_info, _allocator, out_device) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateDevice");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_device_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_device: usize = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut usize) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(physical, host_info, std::ptr::null(), &mut host_device) };
            if result >= 0 && out_device != 0 {
                mem().write_u32(out_device, handles::register_device(physical, host_device));
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyDevice" => handler!(|uc, args| {
            let (device, _allocator) = (handles::host_handle(args.u32()), args.u32());
            let device_command_buffers = handles::command_buffers_for_device(device);
            vk_memory::cleanup_device(device, &device_command_buffers);
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyDevice");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, std::ptr::null()) };
            }
            handles::forget_device(device);
            Ret::Void
        }),
        "vkGetDeviceQueue" => handler!(|uc, args| {
            let (device, family, index, out_queue) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkGetDeviceQueue");
            if raw == 0 {
                return Ret::Void;
            }
            let mut host_queue: usize = 0;
            let function: unsafe extern "C" fn(usize, u32, u32, *mut usize) = unsafe { std::mem::transmute(raw) };
            unsafe { function(device, family, index, &mut host_queue) };
            if out_queue != 0 {
                mem().write_u32(out_queue, handles::register_queue(device, host_queue));
            }
            Ret::Void
        }),
        "vkGetDeviceQueue2" => handler!(|uc, args| {
            let (device, queue_info, out_queue) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkGetDeviceQueue2");
            if raw == 0 {
                return Ret::Void;
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_device_queue_info2_in(&mut arena, queue_info) as *const c_void;
            let mut host_queue: usize = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *mut usize) = unsafe { std::mem::transmute(raw) };
            unsafe { function(device, host_info, &mut host_queue) };
            if out_queue != 0 {
                mem().write_u32(out_queue, handles::register_queue(device, host_queue));
            }
            Ret::Void
        }),
        "vkCreateCommandPool" => handler!(|uc, args| {
            let (device, create_info, _allocator, out_pool) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkCreateCommandPool");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_command_pool_create_info_in(&mut arena, create_info) as *const c_void;
            let mut host_pool: u64 = 0;
            let function: unsafe extern "C" fn(usize, *const c_void, *const c_void, *mut u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, std::ptr::null(), &mut host_pool) };
            if result >= 0 {
                handles::register_command_pool(device, host_pool);
                if out_pool != 0 {
                    mem().write_u64(out_pool, host_pool);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkDestroyCommandPool" => handler!(|uc, args| {
            let (device, pool, _allocator) = (handles::host_handle(args.u32()), args.u64(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDestroyCommandPool");
            if raw != 0 {
                let function: unsafe extern "C" fn(usize, u64, *const c_void) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, pool, std::ptr::null()) };
            }
            let pool_buffers = handles::command_buffers_in_pool(device, pool);
            vk_memory::clear_command_buffers(&pool_buffers);
            handles::forget_command_pool(device, pool);
            Ret::Void
        }),
        "vkAllocateCommandBuffers" => handler!(|uc, args| {
            let (device, allocate_info, out_buffers) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkAllocateCommandBuffers");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let memory = mem();
            let pool = if allocate_info != 0 {
                memory.read_u64(allocate_info + 8)
            } else {
                0
            };
            let count = if allocate_info != 0 {
                memory.read_u32(allocate_info + 20) as usize
            } else {
                0
            };
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_command_buffer_allocate_info_in(&mut arena, allocate_info) as *const c_void;
            let mut host_buffers = vec![0usize; count];
            let buffers_pointer = if out_buffers != 0 && count > 0 {
                host_buffers.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            let function: unsafe extern "C" fn(usize, *const c_void, *mut usize) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, host_info, buffers_pointer) };
            if result >= 0 && out_buffers != 0 {
                vk_memory::clear_command_buffers(&host_buffers);
                for (index, &buffer) in host_buffers.iter().enumerate() {
                    let token = handles::register_command_buffer(device, pool, buffer);
                    memory.write_u32(out_buffers + (index * 4) as u32, token);
                }
            }
            Ret::U32(result as u32)
        }),
        "vkFreeCommandBuffers" => handler!(|uc, args| {
            let (device, pool, count, buffers_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u32() as usize,
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkFreeCommandBuffers");
            let memory = mem();
            let host_buffers: Vec<usize> = if buffers_guest != 0 && count > 0 {
                (0..count)
                    .map(|index| handles::host_handle(memory.read_u32(buffers_guest + (index * 4) as u32)))
                    .collect()
            } else {
                Vec::new()
            };
            if raw != 0 {
                let pointer = if host_buffers.is_empty() {
                    std::ptr::null()
                } else {
                    host_buffers.as_ptr()
                };
                let function: unsafe extern "C" fn(usize, u64, u32, *const usize) = unsafe { std::mem::transmute(raw) };
                unsafe { function(device, pool, count as u32, pointer) };
            }
            vk_memory::clear_command_buffers(&host_buffers);
            handles::forget_command_buffers(device, pool, &host_buffers);
            Ret::Void
        }),
        "vkQueueSubmit" => handler!(|uc, args| {
            let (queue, count, submits_guest, fence) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u64());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkQueueSubmit");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let device = handles::device_for_queue(queue);
            vk_memory::sync_before_submit(device);
            let submitted_command_buffers =
                special_commands::collect_submitted_command_buffers(submits_guest, count as usize);
            let mut arena = MarshalArena::new();
            let host_submits = if guest_range_mapped(submits_guest, count as usize, SIZE32_VK_SUBMIT_INFO) {
                let table = arena.alloc(count as usize * SIZE64_VK_SUBMIT_INFO, ALIGN64_VK_SUBMIT_INFO);
                for i in 0..count as usize {
                    write_vk_submit_info_to_host(
                        &mut arena,
                        submits_guest + (i * SIZE32_VK_SUBMIT_INFO) as u32,
                        unsafe { table.add(i * SIZE64_VK_SUBMIT_INFO) },
                    );
                }
                table as usize
            } else {
                0
            };
            let submit_sequence = vk_memory::record_queue_submit(device, queue, &submitted_command_buffers, fence);
            let function: unsafe extern "C" fn(usize, u32, *const c_void, u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = without_gil(move || unsafe { function(queue, count, host_submits as *const c_void, fence) });
            if result < 0 {
                vk_memory::rollback_queue_submit(device, submit_sequence, fence);
            }
            Ret::U32(result as u32)
        }),
        "vkQueueBindSparse" => handler!(|uc, args| {
            let (queue, count, binds_guest, fence) =
                (handles::host_handle(args.u32()), args.u32(), args.u32(), args.u64());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkQueueBindSparse");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let device = handles::device_for_queue(queue);
            vk_memory::sync_before_submit(device);
            let mut arena = MarshalArena::new();
            let valid_binds = guest_range_mapped(binds_guest, count as usize, SIZE32_VK_BIND_SPARSE_INFO);
            let host_binds = if valid_binds {
                let table = arena.alloc(count as usize * SIZE64_VK_BIND_SPARSE_INFO, ALIGN64_VK_BIND_SPARSE_INFO);
                for i in 0..count as usize {
                    write_vk_bind_sparse_info_to_host(
                        &mut arena,
                        binds_guest + (i * SIZE32_VK_BIND_SPARSE_INFO) as u32,
                        unsafe { table.add(i * SIZE64_VK_BIND_SPARSE_INFO) },
                    );
                }
                table as usize
            } else {
                0
            };
            if valid_binds {
                special_memory::record_sparse_binds(device, binds_guest, count as usize);
            }
            let function: unsafe extern "C" fn(usize, u32, *const c_void, u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result = without_gil(move || unsafe { function(queue, count, host_binds as *const c_void, fence) });
            Ret::U32(result as u32)
        }),
        "vkQueueWaitIdle" => handler!(|uc, args| {
            let queue = handles::host_handle(args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkQueueWaitIdle");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let device = handles::device_for_queue(queue);
            let waited_sequence = vk_memory::current_submit_sequence(device);
            let function: unsafe extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = without_gil(move || unsafe { function(queue) });
            if result == 0 {
                vk_memory::sync_after_queue_wait(device, queue, waited_sequence);
            }
            Ret::U32(result as u32)
        }),
        "vkDeviceWaitIdle" => handler!(|uc, args| {
            let device = handles::host_handle(args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkDeviceWaitIdle");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let waited_sequence = vk_memory::current_submit_sequence(device);
            let function: unsafe extern "C" fn(usize) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = without_gil(move || unsafe { function(device) });
            if result == 0 {
                vk_memory::sync_after_device_wait(device, waited_sequence);
            }
            Ret::U32(result as u32)
        }),
        "vkWaitForFences" => handler!(|uc, args| {
            let (device, count, fences_guest, wait_all, timeout) = (
                handles::host_handle(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u64(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkWaitForFences");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let host_fences: Vec<u64> = if fences_guest != 0 && count > 0 {
                let memory = mem();
                (0..count)
                    .map(|index| memory.read_u64(fences_guest + index * 8))
                    .collect()
            } else {
                Vec::new()
            };
            let pointer = if host_fences.is_empty() {
                0usize
            } else {
                host_fences.as_ptr() as usize
            };
            let function: unsafe extern "C" fn(usize, u32, *const u64, u32, u64) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let result =
                without_gil(move || unsafe { function(device, count, pointer as *const u64, wait_all, timeout) });
            if result == 0 {
                vk_memory::sync_after_fences_wait(device, &host_fences, wait_all != 0);
            }
            Ret::U32(result as u32)
        }),
        "vkGetFenceStatus" => handler!(|uc, args| {
            let (device, fence) = (handles::host_handle(args.u32()), args.u64());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol(&ADDRESS, "vkGetFenceStatus");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64) -> i32 = unsafe { std::mem::transmute(raw) };
            let result = unsafe { function(device, fence) };
            if result == 0 {
                vk_memory::sync_after_fence_status(device, fence);
            }
            Ret::U32(result as u32)
        }),
        "vkQueuePresentKHR" => handler!(|uc, args| {
            let (queue, present_info) = (handles::host_handle(args.u32()), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_queue(&ADDRESS, queue, "vkQueuePresentKHR");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_present_info_khr_in(&mut arena, present_info) as usize;
            let function: unsafe extern "C" fn(usize, *const c_void) -> i32 = unsafe { std::mem::transmute(raw) };
            let started = std::time::Instant::now();
            let result = without_gil(move || unsafe { function(queue, host_info as *const c_void) });
            performance_hint::note_swap(started.elapsed());
            threads::frame_shown();
            Ret::U32(result as u32)
        }),
        "vkAcquireNextImageKHR" => handler!(|uc, args| {
            let (device, swapchain, timeout, semaphore, fence, image_index_guest) = (
                handles::host_handle(args.u32()),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u64(),
                args.u32(),
            );
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkAcquireNextImageKHR");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let function: unsafe extern "C" fn(usize, u64, u64, u64, u64, *mut u32) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let (result, image_index) = without_gil(move || {
                let mut index = 0u32;
                let pointer = if image_index_guest != 0 {
                    &mut index as *mut u32
                } else {
                    std::ptr::null_mut()
                };
                (
                    unsafe { function(device, swapchain, timeout, semaphore, fence, pointer) },
                    index,
                )
            });
            if result >= 0 && image_index_guest != 0 {
                mem().write_u32(image_index_guest, image_index);
            }
            Ret::U32(result as u32)
        }),
        "vkAcquireNextImage2KHR" => handler!(|uc, args| {
            let (device, acquire_info, image_index_guest) = (handles::host_handle(args.u32()), args.u32(), args.u32());
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let raw = host_symbol_for_device(&ADDRESS, device, "vkAcquireNextImage2KHR");
            if raw == 0 {
                return Ret::U32(VK_ERROR_EXTENSION_NOT_PRESENT as u32);
            }
            let mut arena = MarshalArena::new();
            let host_info = marshal_vk_acquire_next_image_info_khr_in(&mut arena, acquire_info) as usize;
            let function: unsafe extern "C" fn(usize, *const c_void, *mut u32) -> i32 =
                unsafe { std::mem::transmute(raw) };
            let (result, image_index) = without_gil(move || {
                let mut index = 0u32;
                let pointer = if image_index_guest != 0 {
                    &mut index as *mut u32
                } else {
                    std::ptr::null_mut()
                };
                (unsafe { function(device, host_info as *const c_void, pointer) }, index)
            });
            if result >= 0 && image_index_guest != 0 {
                mem().write_u32(image_index_guest, image_index);
            }
            Ret::U32(result as u32)
        }),
        _ => None,
    }
}

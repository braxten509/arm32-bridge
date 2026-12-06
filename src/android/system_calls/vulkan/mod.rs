//! Android `libvulkan.so` API 28 bridge: dynamic loader, arena allocator, and dispatch.
//!
//! Used by `super::handler_for` and `super::phone_handles` for all 182 Android API 28
//! `libvulkan.so` functions (Vulkan 1.0, Vulkan 1.1, `VK_KHR_surface`, `VK_KHR_android_surface`,
//! `VK_KHR_swapchain`, and `VK_ANDROID_external_memory_android_hardware_buffer`).
//!
//! Uses `crate::engine::runtime`, `super::vulkan_generated` (generated from Khronos `vk.xml`),
//! and its Vulkan submodules (`handles`, `memory`, `memory_tracking`, `special`,
//! `special_commands`, `special_descriptors`, `special_memory`, `special_data`).
//!
//! Main parts, in order: Android submodules, `NAMES` export list, Vulkan constants, `MarshalArena`,
//! `handler()` dispatch, lazy `libvulkan.so` symbol loader, alias resolver, and VFP float helper.

#[cfg(target_os = "android")]
pub(super) mod handles;
#[cfg(target_os = "android")]
pub(super) mod memory;
#[cfg(any(target_os = "android", test))]
mod memory_tracking;
#[cfg(target_os = "android")]
mod special;
#[cfg(target_os = "android")]
mod special_commands;
#[cfg(target_os = "android")]
mod special_data;
#[cfg(target_os = "android")]
mod special_descriptors;
#[cfg(target_os = "android")]
mod special_memory;

#[cfg(target_os = "android")]
use std::alloc::{alloc_zeroed, dealloc, handle_alloc_error, Layout};
#[cfg(target_os = "android")]
use std::ffi::{c_char, c_void, CString};
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_os = "android")]
use std::sync::OnceLock;

#[cfg(target_os = "android")]
use crate::engine::memory::layout;
use crate::engine::runtime::Handler;
#[cfg(target_os = "android")]
use crate::engine::runtime::{self, Uc};

/// Vulkan result error returned when the host loader does not expose a requested symbol.
#[cfg(target_os = "android")]
pub(super) const VK_ERROR_EXTENSION_NOT_PRESENT: i32 = -7;
/// Vulkan result error returned when allocating a guest shadow buffer fails.
#[cfg(target_os = "android")]
pub(super) const VK_ERROR_OUT_OF_HOST_MEMORY: i32 = -1;
/// Vulkan result error returned when mapping fails.
#[cfg(target_os = "android")]
pub(super) const VK_ERROR_MEMORY_MAP_FAILED: i32 = -5;
/// Maximum `pNext` chain nesting depth per chain to prevent cyclic-chain hangs.
#[cfg(target_os = "android")]
const MAX_PNEXT_STEPS: usize = 64;

/// All 182 Android API 28 `libvulkan.so` functions handled on the phone build.
pub const NAMES: &[&str] = &[
    "vkAcquireNextImage2KHR",
    "vkAcquireNextImageKHR",
    "vkAllocateCommandBuffers",
    "vkAllocateDescriptorSets",
    "vkAllocateMemory",
    "vkBeginCommandBuffer",
    "vkBindBufferMemory",
    "vkBindBufferMemory2",
    "vkBindImageMemory",
    "vkBindImageMemory2",
    "vkCmdBeginQuery",
    "vkCmdBeginRenderPass",
    "vkCmdBindDescriptorSets",
    "vkCmdBindIndexBuffer",
    "vkCmdBindPipeline",
    "vkCmdBindVertexBuffers",
    "vkCmdBlitImage",
    "vkCmdClearAttachments",
    "vkCmdClearColorImage",
    "vkCmdClearDepthStencilImage",
    "vkCmdCopyBuffer",
    "vkCmdCopyBufferToImage",
    "vkCmdCopyImage",
    "vkCmdCopyImageToBuffer",
    "vkCmdCopyQueryPoolResults",
    "vkCmdDispatch",
    "vkCmdDispatchBase",
    "vkCmdDispatchIndirect",
    "vkCmdDraw",
    "vkCmdDrawIndexed",
    "vkCmdDrawIndexedIndirect",
    "vkCmdDrawIndirect",
    "vkCmdEndQuery",
    "vkCmdEndRenderPass",
    "vkCmdExecuteCommands",
    "vkCmdFillBuffer",
    "vkCmdNextSubpass",
    "vkCmdPipelineBarrier",
    "vkCmdPushConstants",
    "vkCmdResetEvent",
    "vkCmdResetQueryPool",
    "vkCmdResolveImage",
    "vkCmdSetBlendConstants",
    "vkCmdSetDepthBias",
    "vkCmdSetDepthBounds",
    "vkCmdSetDeviceMask",
    "vkCmdSetEvent",
    "vkCmdSetLineWidth",
    "vkCmdSetScissor",
    "vkCmdSetStencilCompareMask",
    "vkCmdSetStencilReference",
    "vkCmdSetStencilWriteMask",
    "vkCmdSetViewport",
    "vkCmdUpdateBuffer",
    "vkCmdWaitEvents",
    "vkCmdWriteTimestamp",
    "vkCreateAndroidSurfaceKHR",
    "vkCreateBuffer",
    "vkCreateBufferView",
    "vkCreateCommandPool",
    "vkCreateComputePipelines",
    "vkCreateDescriptorPool",
    "vkCreateDescriptorSetLayout",
    "vkCreateDescriptorUpdateTemplate",
    "vkCreateDevice",
    "vkCreateEvent",
    "vkCreateFence",
    "vkCreateFramebuffer",
    "vkCreateGraphicsPipelines",
    "vkCreateImage",
    "vkCreateImageView",
    "vkCreateInstance",
    "vkCreatePipelineCache",
    "vkCreatePipelineLayout",
    "vkCreateQueryPool",
    "vkCreateRenderPass",
    "vkCreateSampler",
    "vkCreateSamplerYcbcrConversion",
    "vkCreateSemaphore",
    "vkCreateShaderModule",
    "vkCreateSwapchainKHR",
    "vkDestroyBuffer",
    "vkDestroyBufferView",
    "vkDestroyCommandPool",
    "vkDestroyDescriptorPool",
    "vkDestroyDescriptorSetLayout",
    "vkDestroyDescriptorUpdateTemplate",
    "vkDestroyDevice",
    "vkDestroyEvent",
    "vkDestroyFence",
    "vkDestroyFramebuffer",
    "vkDestroyImage",
    "vkDestroyImageView",
    "vkDestroyInstance",
    "vkDestroyPipeline",
    "vkDestroyPipelineCache",
    "vkDestroyPipelineLayout",
    "vkDestroyQueryPool",
    "vkDestroyRenderPass",
    "vkDestroySampler",
    "vkDestroySamplerYcbcrConversion",
    "vkDestroySemaphore",
    "vkDestroyShaderModule",
    "vkDestroySurfaceKHR",
    "vkDestroySwapchainKHR",
    "vkDeviceWaitIdle",
    "vkEndCommandBuffer",
    "vkEnumerateDeviceExtensionProperties",
    "vkEnumerateDeviceLayerProperties",
    "vkEnumerateInstanceExtensionProperties",
    "vkEnumerateInstanceLayerProperties",
    "vkEnumerateInstanceVersion",
    "vkEnumeratePhysicalDeviceGroups",
    "vkEnumeratePhysicalDevices",
    "vkFlushMappedMemoryRanges",
    "vkFreeCommandBuffers",
    "vkFreeDescriptorSets",
    "vkFreeMemory",
    "vkGetAndroidHardwareBufferPropertiesANDROID",
    "vkGetBufferMemoryRequirements",
    "vkGetBufferMemoryRequirements2",
    "vkGetDescriptorSetLayoutSupport",
    "vkGetDeviceGroupPeerMemoryFeatures",
    "vkGetDeviceGroupPresentCapabilitiesKHR",
    "vkGetDeviceGroupSurfacePresentModesKHR",
    "vkGetDeviceMemoryCommitment",
    "vkGetDeviceProcAddr",
    "vkGetDeviceQueue",
    "vkGetDeviceQueue2",
    "vkGetEventStatus",
    "vkGetFenceStatus",
    "vkGetImageMemoryRequirements",
    "vkGetImageMemoryRequirements2",
    "vkGetImageSparseMemoryRequirements",
    "vkGetImageSparseMemoryRequirements2",
    "vkGetImageSubresourceLayout",
    "vkGetInstanceProcAddr",
    "vkGetMemoryAndroidHardwareBufferANDROID",
    "vkGetPhysicalDeviceExternalBufferProperties",
    "vkGetPhysicalDeviceExternalFenceProperties",
    "vkGetPhysicalDeviceExternalSemaphoreProperties",
    "vkGetPhysicalDeviceFeatures",
    "vkGetPhysicalDeviceFeatures2",
    "vkGetPhysicalDeviceFormatProperties",
    "vkGetPhysicalDeviceFormatProperties2",
    "vkGetPhysicalDeviceImageFormatProperties",
    "vkGetPhysicalDeviceImageFormatProperties2",
    "vkGetPhysicalDeviceMemoryProperties",
    "vkGetPhysicalDeviceMemoryProperties2",
    "vkGetPhysicalDevicePresentRectanglesKHR",
    "vkGetPhysicalDeviceProperties",
    "vkGetPhysicalDeviceProperties2",
    "vkGetPhysicalDeviceQueueFamilyProperties",
    "vkGetPhysicalDeviceQueueFamilyProperties2",
    "vkGetPhysicalDeviceSparseImageFormatProperties",
    "vkGetPhysicalDeviceSparseImageFormatProperties2",
    "vkGetPhysicalDeviceSurfaceCapabilitiesKHR",
    "vkGetPhysicalDeviceSurfaceFormatsKHR",
    "vkGetPhysicalDeviceSurfacePresentModesKHR",
    "vkGetPhysicalDeviceSurfaceSupportKHR",
    "vkGetPipelineCacheData",
    "vkGetQueryPoolResults",
    "vkGetRenderAreaGranularity",
    "vkGetSwapchainImagesKHR",
    "vkInvalidateMappedMemoryRanges",
    "vkMapMemory",
    "vkMergePipelineCaches",
    "vkQueueBindSparse",
    "vkQueuePresentKHR",
    "vkQueueSubmit",
    "vkQueueWaitIdle",
    "vkResetCommandBuffer",
    "vkResetCommandPool",
    "vkResetDescriptorPool",
    "vkResetEvent",
    "vkResetFences",
    "vkSetEvent",
    "vkTrimCommandPool",
    "vkUnmapMemory",
    "vkUpdateDescriptorSetWithTemplate",
    "vkUpdateDescriptorSets",
    "vkWaitForFences",
];

/// Stable-address aligned arena for temporary LP64 structs and pointer arrays during one Vulkan call.
#[cfg(target_os = "android")]
pub(super) struct MarshalArena {
    blocks: Vec<(*mut u8, Layout)>,
    pnext_depth: usize,
}

#[cfg(target_os = "android")]
impl MarshalArena {
    pub(super) fn new() -> Self {
        Self {
            blocks: Vec::new(),
            pnext_depth: 0,
        }
    }

    /// Allocates a zero-initialized host block with exact `alignment` that stays pinned until drop.
    pub(super) fn alloc(&mut self, size: usize, alignment: usize) -> *mut u8 {
        let clamped_size = size.max(1);
        let clamped_alignment = alignment.max(1).next_power_of_two();
        let layout =
            Layout::from_size_align(clamped_size, clamped_alignment).expect("invalid MarshalArena allocation layout");
        let pointer = unsafe { alloc_zeroed(layout) };
        if pointer.is_null() {
            handle_alloc_error(layout);
        }
        self.blocks.push((pointer, layout));
        pointer
    }

    /// Enters one `pNext` chain link, returning false when the per-chain depth cap is reached.
    pub(super) fn enter_pnext(&mut self) -> bool {
        if self.pnext_depth >= MAX_PNEXT_STEPS {
            return false;
        }
        self.pnext_depth += 1;
        true
    }

    /// Leaves one `pNext` chain link after returning from nested marshaling.
    pub(super) fn leave_pnext(&mut self) {
        self.pnext_depth = self.pnext_depth.saturating_sub(1);
    }
}

/// Checks with overflow protection whether `[guest, guest + count * element_size)` is mapped.
#[cfg(target_os = "android")]
pub(super) fn guest_range_mapped(guest: u32, count: usize, element_size: usize) -> bool {
    if guest == 0 || count == 0 {
        return false;
    }
    let Some(byte_length) = (count as u64).checked_mul(element_size as u64) else {
        return false;
    };
    let Some(end) = u64::from(guest).checked_add(byte_length) else {
        return false;
    };
    layout().mapped(guest, end)
}

#[cfg(target_os = "android")]
impl Drop for MarshalArena {
    fn drop(&mut self) {
        for (pointer, layout) in self.blocks.drain(..) {
            unsafe { dealloc(pointer, layout) };
        }
    }
}

/// Dispatches any supported Vulkan function (including Vulkan 1.1 KHR aliases on Android).
pub fn handler(name: &str) -> Option<Handler> {
    #[cfg(target_os = "android")]
    {
        let canonical = canonical_proc_name(name);
        special::handler(canonical)
            .or_else(|| special_memory::handler(canonical))
            .or_else(|| special_commands::handler(canonical))
            .or_else(|| special_descriptors::handler(canonical))
            .or_else(|| special_data::handler(canonical))
            .or_else(|| super::vulkan_generated::handler(canonical))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = name;
        None
    }
}

/// Maps promoted Vulkan 1.1 KHR extension command aliases to their core API 28 handler names.
#[cfg(target_os = "android")]
pub(super) fn canonical_proc_name(name: &str) -> &str {
    match name {
        "vkBindBufferMemory2KHR" => "vkBindBufferMemory2",
        "vkBindImageMemory2KHR" => "vkBindImageMemory2",
        "vkCmdDispatchBaseKHR" => "vkCmdDispatchBase",
        "vkCmdSetDeviceMaskKHR" => "vkCmdSetDeviceMask",
        "vkCreateDescriptorUpdateTemplateKHR" => "vkCreateDescriptorUpdateTemplate",
        "vkCreateSamplerYcbcrConversionKHR" => "vkCreateSamplerYcbcrConversion",
        "vkDestroyDescriptorUpdateTemplateKHR" => "vkDestroyDescriptorUpdateTemplate",
        "vkDestroySamplerYcbcrConversionKHR" => "vkDestroySamplerYcbcrConversion",
        "vkEnumeratePhysicalDeviceGroupsKHR" => "vkEnumeratePhysicalDeviceGroups",
        "vkGetBufferMemoryRequirements2KHR" => "vkGetBufferMemoryRequirements2",
        "vkGetDescriptorSetLayoutSupportKHR" => "vkGetDescriptorSetLayoutSupport",
        "vkGetDeviceGroupPeerMemoryFeaturesKHR" => "vkGetDeviceGroupPeerMemoryFeatures",
        "vkGetImageMemoryRequirements2KHR" => "vkGetImageMemoryRequirements2",
        "vkGetImageSparseMemoryRequirements2KHR" => "vkGetImageSparseMemoryRequirements2",
        "vkGetPhysicalDeviceExternalBufferPropertiesKHR" => "vkGetPhysicalDeviceExternalBufferProperties",
        "vkGetPhysicalDeviceExternalFencePropertiesKHR" => "vkGetPhysicalDeviceExternalFenceProperties",
        "vkGetPhysicalDeviceExternalSemaphorePropertiesKHR" => "vkGetPhysicalDeviceExternalSemaphoreProperties",
        "vkGetPhysicalDeviceFeatures2KHR" => "vkGetPhysicalDeviceFeatures2",
        "vkGetPhysicalDeviceFormatProperties2KHR" => "vkGetPhysicalDeviceFormatProperties2",
        "vkGetPhysicalDeviceImageFormatProperties2KHR" => "vkGetPhysicalDeviceImageFormatProperties2",
        "vkGetPhysicalDeviceMemoryProperties2KHR" => "vkGetPhysicalDeviceMemoryProperties2",
        "vkGetPhysicalDeviceProperties2KHR" => "vkGetPhysicalDeviceProperties2",
        "vkGetPhysicalDeviceQueueFamilyProperties2KHR" => "vkGetPhysicalDeviceQueueFamilyProperties2",
        "vkGetPhysicalDeviceSparseImageFormatProperties2KHR" => "vkGetPhysicalDeviceSparseImageFormatProperties2",
        "vkTrimCommandPoolKHR" => "vkTrimCommandPool",
        "vkUpdateDescriptorSetWithTemplateKHR" => "vkUpdateDescriptorSetWithTemplate",
        _ => name,
    }
}

/// Maps promoted Vulkan 1.1 core command names back to their KHR extension aliases.
#[cfg(target_os = "android")]
pub(super) fn khr_alias_name(core_name: &str) -> Option<&'static str> {
    match core_name {
        "vkBindBufferMemory2" => Some("vkBindBufferMemory2KHR"),
        "vkBindImageMemory2" => Some("vkBindImageMemory2KHR"),
        "vkCmdDispatchBase" => Some("vkCmdDispatchBaseKHR"),
        "vkCmdSetDeviceMask" => Some("vkCmdSetDeviceMaskKHR"),
        "vkCreateDescriptorUpdateTemplate" => Some("vkCreateDescriptorUpdateTemplateKHR"),
        "vkCreateSamplerYcbcrConversion" => Some("vkCreateSamplerYcbcrConversionKHR"),
        "vkDestroyDescriptorUpdateTemplate" => Some("vkDestroyDescriptorUpdateTemplateKHR"),
        "vkDestroySamplerYcbcrConversion" => Some("vkDestroySamplerYcbcrConversionKHR"),
        "vkEnumeratePhysicalDeviceGroups" => Some("vkEnumeratePhysicalDeviceGroupsKHR"),
        "vkGetBufferMemoryRequirements2" => Some("vkGetBufferMemoryRequirements2KHR"),
        "vkGetDescriptorSetLayoutSupport" => Some("vkGetDescriptorSetLayoutSupportKHR"),
        "vkGetDeviceGroupPeerMemoryFeatures" => Some("vkGetDeviceGroupPeerMemoryFeaturesKHR"),
        "vkGetImageMemoryRequirements2" => Some("vkGetImageMemoryRequirements2KHR"),
        "vkGetImageSparseMemoryRequirements2" => Some("vkGetImageSparseMemoryRequirements2KHR"),
        "vkGetPhysicalDeviceExternalBufferProperties" => Some("vkGetPhysicalDeviceExternalBufferPropertiesKHR"),
        "vkGetPhysicalDeviceExternalFenceProperties" => Some("vkGetPhysicalDeviceExternalFencePropertiesKHR"),
        "vkGetPhysicalDeviceExternalSemaphoreProperties" => Some("vkGetPhysicalDeviceExternalSemaphorePropertiesKHR"),
        "vkGetPhysicalDeviceFeatures2" => Some("vkGetPhysicalDeviceFeatures2KHR"),
        "vkGetPhysicalDeviceFormatProperties2" => Some("vkGetPhysicalDeviceFormatProperties2KHR"),
        "vkGetPhysicalDeviceImageFormatProperties2" => Some("vkGetPhysicalDeviceImageFormatProperties2KHR"),
        "vkGetPhysicalDeviceMemoryProperties2" => Some("vkGetPhysicalDeviceMemoryProperties2KHR"),
        "vkGetPhysicalDeviceProperties2" => Some("vkGetPhysicalDeviceProperties2KHR"),
        "vkGetPhysicalDeviceQueueFamilyProperties2" => Some("vkGetPhysicalDeviceQueueFamilyProperties2KHR"),
        "vkGetPhysicalDeviceSparseImageFormatProperties2" => Some("vkGetPhysicalDeviceSparseImageFormatProperties2KHR"),
        "vkTrimCommandPool" => Some("vkTrimCommandPoolKHR"),
        "vkUpdateDescriptorSetWithTemplate" => Some("vkUpdateDescriptorSetWithTemplateKHR"),
        _ => None,
    }
}

/// Resolves and caches a host `libvulkan.so` exported symbol address.
#[cfg(target_os = "android")]
pub(super) fn host_symbol(cache: &AtomicUsize, name: &str) -> usize {
    let cached = cache.load(Ordering::Acquire);
    if cached != 0 {
        return if cached == 1 { 0 } else { cached };
    }
    let resolved = lookup_raw_symbol(name);
    cache.store(if resolved == 0 { 1 } else { resolved }, Ordering::Release);
    resolved
}

/// Resolves an instance-level extension or promoted command via `dlsym` then `vkGetInstanceProcAddr`.
#[cfg(target_os = "android")]
pub(super) fn host_symbol_for_instance(cache: &AtomicUsize, instance: usize, name: &str) -> usize {
    let direct = host_symbol(cache, name);
    if direct != 0 {
        return direct;
    }
    if instance != 0 {
        let resolved = host_instance_proc(instance, name);
        if resolved != 0 {
            return resolved;
        }
    }
    if let Some(alias) = khr_alias_name(name) {
        let alias_direct = lookup_raw_symbol(alias);
        if alias_direct != 0 {
            return alias_direct;
        }
        if instance != 0 {
            return host_instance_proc(instance, alias);
        }
    }
    0
}

/// Resolves a physical-device extension or promoted command via `dlsym` then its owning instance.
#[cfg(target_os = "android")]
pub(super) fn host_symbol_for_physical(cache: &AtomicUsize, physical: usize, name: &str) -> usize {
    let instance = handles::instance_for_physical(physical);
    host_symbol_for_instance(cache, instance, name)
}

/// Resolves a device-level extension or promoted command via `dlsym` then `vkGetDeviceProcAddr`.
#[cfg(target_os = "android")]
pub(super) fn host_symbol_for_device(cache: &AtomicUsize, device: usize, name: &str) -> usize {
    let direct = host_symbol(cache, name);
    if direct != 0 {
        return direct;
    }
    if device != 0 {
        let resolved = host_device_proc(device, name);
        if resolved != 0 {
            return resolved;
        }
    }
    if let Some(alias) = khr_alias_name(name) {
        let alias_direct = lookup_raw_symbol(alias);
        if alias_direct != 0 {
            return alias_direct;
        }
        if device != 0 {
            return host_device_proc(device, alias);
        }
    }
    0
}

/// Resolves a queue-level extension or promoted command via `dlsym` then its owning device.
#[cfg(target_os = "android")]
pub(super) fn host_symbol_for_queue(cache: &AtomicUsize, queue: usize, name: &str) -> usize {
    let device = handles::device_for_queue(queue);
    host_symbol_for_device(cache, device, name)
}

/// Resolves a command-buffer extension or promoted command via `dlsym` then its owning device.
#[cfg(target_os = "android")]
pub(super) fn host_symbol_for_command_buffer(cache: &AtomicUsize, command_buffer: usize, name: &str) -> usize {
    let device = handles::device_for_command_buffer(command_buffer);
    host_symbol_for_device(cache, device, name)
}

/// Queries host `vkGetInstanceProcAddr(instance, name)` to check host support.
#[cfg(target_os = "android")]
pub(super) fn host_instance_proc(instance: usize, name: &str) -> usize {
    static GET_INSTANCE_PROC: AtomicUsize = AtomicUsize::new(0);
    let raw = host_symbol(&GET_INSTANCE_PROC, "vkGetInstanceProcAddr");
    if raw == 0 {
        return 0;
    }
    let Ok(symbol) = CString::new(name) else {
        return 0;
    };
    let function: unsafe extern "C" fn(usize, *const c_char) -> usize = unsafe { std::mem::transmute(raw) };
    unsafe { function(instance, symbol.as_ptr()) }
}

/// Queries host `vkGetDeviceProcAddr(device, name)` to check host support.
#[cfg(target_os = "android")]
pub(super) fn host_device_proc(device: usize, name: &str) -> usize {
    static GET_DEVICE_PROC: AtomicUsize = AtomicUsize::new(0);
    let raw = host_symbol(&GET_DEVICE_PROC, "vkGetDeviceProcAddr");
    if raw == 0 {
        return 0;
    }
    let Ok(symbol) = CString::new(name) else {
        return 0;
    };
    let function: unsafe extern "C" fn(usize, *const c_char) -> usize = unsafe { std::mem::transmute(raw) };
    unsafe { function(device, symbol.as_ptr()) }
}

/// Reads ARM32 VFP register `s0..s15` for Android's `pcs("aapcs-vfp")` Vulkan float parameters.
#[cfg(target_os = "android")]
pub(super) fn read_vfp_f32(uc: &Uc, index: usize) -> f32 {
    let double_bits = if let Some(native) = uc.get_data().native.as_deref().filter(|native| native.active) {
        let double_index = index / 2;
        native.state.q[double_index / 2][double_index % 2]
    } else {
        uc.reg_read(runtime::double_register(index / 2)).unwrap_or(0)
    };
    let bits = if index.is_multiple_of(2) {
        double_bits as u32
    } else {
        (double_bits >> 32) as u32
    };
    f32::from_bits(bits)
}

#[cfg(target_os = "android")]
static VULKAN_HANDLE: OnceLock<usize> = OnceLock::new();

/// Whether host `libvulkan.so` is available on this device.
pub fn available() -> bool {
    #[cfg(target_os = "android")]
    {
        vulkan_library() != 0
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Whether host `libvulkan.so` is already loaded without triggering `dlopen`.
pub fn is_loaded() -> bool {
    #[cfg(target_os = "android")]
    {
        VULKAN_HANDLE.get().copied().is_some_and(|handle| handle != 0)
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(target_os = "android")]
fn vulkan_library() -> usize {
    *VULKAN_HANDLE.get_or_init(|| {
        let handle = unsafe { libc::dlopen(c"libvulkan.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            // Clear host thread dlerror so probing Vulkan does not leak stale diagnostics.
            let _ = unsafe { libc::dlerror() };
        }
        handle as usize
    })
}

#[cfg(target_os = "android")]
fn lookup_raw_symbol(name: &str) -> usize {
    let library = vulkan_library();
    if library == 0 {
        return 0;
    }
    let Ok(symbol) = CString::new(name) else {
        return 0;
    };
    unsafe { libc::dlsym(library as *mut c_void, symbol.as_ptr()) as usize }
}

//! Dispatchable Vulkan handle table, parent-child lifetime tracking, and Android interop helpers.
//!
//! Used by `super::special`, `super::special_memory`, `super::special_data`, and
//! `super::super::vulkan_generated`. Uses `super::super::egl` and `super::super::android::hardware_buffer`
//! for `ANativeWindow*` and `AHardwareBuffer*` handle interop and refcount bookkeeping.
//!
//! Maps 64-bit pointer-sized dispatchable handles (`VkInstance`, `VkPhysicalDevice`, `VkDevice`,
//! `VkQueue`, `VkCommandBuffer`) stably to 32-bit unmapped guest tokens (`0xE400_0000+`), tracks
//! parent ownership so destroying an instance, device, or command pool cleans up child tokens,
//! and stores `VkDescriptorUpdateTemplate` entry spans for `vkUpdateDescriptorSetWithTemplate`.
//!
//! Main parts, in order: token range constant, `HandleState`, core handle mapping functions,
//! parent-child lifecycle registration, descriptor template metadata, and Android surface/AHB bridges.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Mutex;

use super::super::android::hardware_buffer;
use super::super::egl;

/// Unmapped high-address range for 32-bit guest Vulkan dispatchable handle tokens.
const HANDLE_BASE: u32 = 0xE400_0000;

/// Cached field metadata for one `VkDescriptorUpdateTemplateEntry`.
#[derive(Clone, Copy)]
pub(super) struct DescriptorTemplateEntry {
    pub(super) destination_binding: u32,
    pub(super) destination_array_element: u32,
    pub(super) descriptor_count: u32,
    pub(super) descriptor_type: u32,
    pub(super) offset: usize,
    pub(super) stride: usize,
}

/// Cached byte span and entries for a `VkDescriptorUpdateTemplate`.
#[derive(Clone, Default)]
pub(super) struct DescriptorTemplateInfo {
    pub(super) byte_span: usize,
    pub(super) entries: Vec<DescriptorTemplateEntry>,
}

#[derive(Default)]
struct HandleState {
    next_slot: u32,
    host_to_guest: HashMap<usize, u32>,
    guest_to_host: HashMap<u32, usize>,
    instance_physicals: HashMap<usize, HashSet<usize>>,
    physical_instance: HashMap<usize, usize>,
    device_physical: HashMap<usize, usize>,
    queue_device: HashMap<usize, usize>,
    device_queues: HashMap<usize, HashSet<usize>>,
    device_pools: HashMap<usize, HashSet<u64>>,
    pool_buffers: HashMap<(usize, u64), HashSet<usize>>,
    buffer_device: HashMap<usize, usize>,
    templates: HashMap<(usize, u64), DescriptorTemplateInfo>,
}

static STATE: Mutex<Option<HandleState>> = Mutex::new(None);

/// Translates a 32-bit guest dispatchable handle into its 64-bit host pointer (0 for null).
pub(in crate::android::system_calls) fn host_handle(guest: u32) -> usize {
    if guest == 0 {
        return 0;
    }
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.guest_to_host.get(&guest).copied())
        .unwrap_or(0)
}

/// Returns (or assigns) the stable 32-bit guest handle for a 64-bit host dispatchable handle.
pub(in crate::android::system_calls) fn guest_handle(host: usize) -> u32 {
    if host == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    if let Some(&existing) = table.host_to_guest.get(&host) {
        return existing;
    }
    allocate_token(table, host)
}

/// Records a newly created `VkInstance`.
pub(super) fn register_instance(instance: usize) -> u32 {
    if instance == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.instance_physicals.entry(instance).or_default();
    if let Some(&existing) = table.host_to_guest.get(&instance) {
        return existing;
    }
    allocate_token(table, instance)
}

/// Records a `VkPhysicalDevice` owned by `instance`.
pub(super) fn register_physical_device(instance: usize, physical: usize) -> u32 {
    if physical == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.instance_physicals.entry(instance).or_default().insert(physical);
    table.physical_instance.insert(physical, instance);
    if let Some(&existing) = table.host_to_guest.get(&physical) {
        return existing;
    }
    allocate_token(table, physical)
}

/// Returns the owning `VkInstance` for `physical`, or 0 if unknown.
pub(super) fn instance_for_physical(physical: usize) -> usize {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.physical_instance.get(&physical).copied())
        .unwrap_or(0)
}

/// Forgets `instance` and every `VkPhysicalDevice` associated with it, returning those physical handles.
pub(super) fn forget_instance(instance: usize) -> Vec<usize> {
    if instance == 0 {
        return Vec::new();
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return Vec::new();
    };
    let mut removed_physicals = Vec::new();
    if let Some(physicals) = table.instance_physicals.remove(&instance) {
        for physical in physicals {
            table.physical_instance.remove(&physical);
            remove_token(table, physical);
            removed_physicals.push(physical);
        }
    }
    remove_token(table, instance);
    removed_physicals
}

/// Records a `VkDevice` created from `physical`.
pub(super) fn register_device(physical: usize, device: usize) -> u32 {
    if device == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.device_physical.insert(device, physical);
    table.device_queues.entry(device).or_default();
    table.device_pools.entry(device).or_default();
    if let Some(&existing) = table.host_to_guest.get(&device) {
        return existing;
    }
    allocate_token(table, device)
}

/// Returns the `VkPhysicalDevice` that created `device`.
pub(super) fn physical_for_device(device: usize) -> usize {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.device_physical.get(&device).copied())
        .unwrap_or(0)
}

/// Records a `VkQueue` owned by `device`.
pub(super) fn register_queue(device: usize, queue: usize) -> u32 {
    if queue == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.queue_device.insert(queue, device);
    table.device_queues.entry(device).or_default().insert(queue);
    if let Some(&existing) = table.host_to_guest.get(&queue) {
        return existing;
    }
    allocate_token(table, queue)
}

/// Returns the owning `VkDevice` for `queue`.
pub(super) fn device_for_queue(queue: usize) -> usize {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.queue_device.get(&queue).copied())
        .unwrap_or(0)
}

/// Records a `VkCommandPool` created on `device`.
pub(super) fn register_command_pool(device: usize, pool: u64) {
    if device == 0 || pool == 0 {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.device_pools.entry(device).or_default().insert(pool);
}

/// Records one `VkCommandBuffer` allocated from `(device, pool)`.
pub(super) fn register_command_buffer(device: usize, pool: u64, buffer: usize) -> u32 {
    if buffer == 0 {
        return 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(HandleState::default);
    table.pool_buffers.entry((device, pool)).or_default().insert(buffer);
    table.buffer_device.insert(buffer, device);
    if let Some(&existing) = table.host_to_guest.get(&buffer) {
        return existing;
    }
    allocate_token(table, buffer)
}

/// Returns the owning `VkDevice` for a `VkCommandBuffer`, or 0 if unknown.
pub(super) fn device_for_command_buffer(buffer: usize) -> usize {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.buffer_device.get(&buffer).copied())
        .unwrap_or(0)
}

/// Returns all live host `VkCommandBuffer` handles allocated from `(device, pool)`.
pub(super) fn command_buffers_in_pool(device: usize, pool: u64) -> Vec<usize> {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.pool_buffers.get(&(device, pool)))
        .map(|buffers| buffers.iter().copied().collect())
        .unwrap_or_default()
}

/// Returns all live host `VkCommandBuffer` handles owned by `device`.
pub(super) fn command_buffers_for_device(device: usize) -> Vec<usize> {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .map(|table| {
            table
                .buffer_device
                .iter()
                .filter_map(|(&buffer, &owner)| (owner == device).then_some(buffer))
                .collect()
        })
        .unwrap_or_default()
}

/// Forgets specific `VkCommandBuffer`s freed from `(device, pool)`.
pub(super) fn forget_command_buffers(device: usize, pool: u64, buffers: &[usize]) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return;
    };
    if let Some(owned) = table.pool_buffers.get_mut(&(device, pool)) {
        for &buffer in buffers {
            owned.remove(&buffer);
        }
    }
    for &buffer in buffers {
        table.buffer_device.remove(&buffer);
        remove_token(table, buffer);
    }
}

/// Forgets a `VkCommandPool` and all `VkCommandBuffer`s allocated from it.
pub(super) fn forget_command_pool(device: usize, pool: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return;
    };
    if let Some(pools) = table.device_pools.get_mut(&device) {
        pools.remove(&pool);
    }
    if let Some(buffers) = table.pool_buffers.remove(&(device, pool)) {
        for buffer in buffers {
            table.buffer_device.remove(&buffer);
            remove_token(table, buffer);
        }
    }
}

/// Forgets `device` and every queue, command pool, command buffer, and template owned by it.
pub(super) fn forget_device(device: usize) {
    if device == 0 {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return;
    };
    table.device_physical.remove(&device);
    if let Some(queues) = table.device_queues.remove(&device) {
        for queue in queues {
            table.queue_device.remove(&queue);
            remove_token(table, queue);
        }
    }
    if let Some(pools) = table.device_pools.remove(&device) {
        for pool in pools {
            if let Some(buffers) = table.pool_buffers.remove(&(device, pool)) {
                for buffer in buffers {
                    table.buffer_device.remove(&buffer);
                    remove_token(table, buffer);
                }
            }
        }
    }
    table.buffer_device.retain(|_, owner| *owner != device);
    table.templates.retain(|&(owner, _), _| owner != device);
    remove_token(table, device);
}

/// Records the byte span and entries read from `pData` by a `VkDescriptorUpdateTemplate`.
pub(super) fn record_template_info(device: usize, template: u64, info: DescriptorTemplateInfo) {
    if device == 0 || template == 0 {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(HandleState::default)
        .templates
        .insert((device, template), info);
}

/// Removes descriptor template metadata when destroyed.
pub(super) fn forget_template(device: usize, template: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(table) = guard.as_mut() {
        table.templates.remove(&(device, template));
    }
}

/// Returns the recorded span and entries of `pData` for `vkUpdateDescriptorSetWithTemplate`.
pub(super) fn template_info(device: usize, template: u64) -> DescriptorTemplateInfo {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .and_then(|table| table.templates.get(&(device, template)).cloned())
        .unwrap_or_default()
}

/// Translates a 32-bit guest `ANativeWindow*` handle into the 64-bit host pointer via `egl`.
pub(in crate::android::system_calls) fn native_window_host(guest: u32) -> usize {
    let window = egl::object_for(guest);
    if !window.is_null() {
        egl::apply_preferred_frame_rate(window, "vkCreateAndroidSurfaceKHR");
    }
    window as usize
}

/// Translates a 32-bit guest `AHardwareBuffer*` handle into the 64-bit host pointer via `egl`.
pub(in crate::android::system_calls) fn hardware_buffer_host(guest: u32) -> usize {
    egl::object_for(guest) as usize
}

/// Translates a Vulkan-exported `AHardwareBuffer*` into a guest handle and records its acquired ref.
pub(super) fn hardware_buffer_guest(host: *mut c_void) -> u32 {
    if host.is_null() {
        return 0;
    }
    hardware_buffer::track_acquired_buffer(host);
    egl::handle_for(host)
}

fn allocate_token(table: &mut HandleState, host: usize) -> u32 {
    loop {
        table.next_slot = table.next_slot.wrapping_add(1).max(1);
        let token = HANDLE_BASE.wrapping_add(table.next_slot.wrapping_mul(4));
        if token != 0 && !table.guest_to_host.contains_key(&token) {
            table.guest_to_host.insert(token, host);
            table.host_to_guest.insert(host, token);
            return token;
        }
    }
}

fn remove_token(table: &mut HandleState, host: usize) {
    if let Some(token) = table.host_to_guest.remove(&host) {
        table.guest_to_host.remove(&token);
    }
}

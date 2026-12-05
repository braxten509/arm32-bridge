//! Vulkan `vkMapMemory` shadow guest buffers and diff-based coherent CPU/GPU synchronization.
//!
//! Used by `super::special` and `super::special_memory`. Uses `super::handles`, `super::host_symbol`,
//! `super::super::vulkan_generated`, and `crate::engine::runtime`.
//!
//! Host Vulkan maps device memory at arbitrary 64-bit addresses outside the 32-bit guest address
//! space. Each active `vkMapMemory` range receives an alignment-matched shadow buffer in guest heap
//! memory protected by a per-mapping mutex so parallel unmap/free cannot race with sync sweeps.
//!
//! Host-coherent mappings keep a baseline snapshot so submit/unmap copies only CPU-modified bytes
//! (preserving live GPU results) and wait sync pulls only GPU-modified bytes not overwritten by CPU.
//!
//! Main parts, in order: Vulkan constants, mapping state types, allocation/binding trackers,
//! map/unmap/flush/invalidate handlers, coherent submit/wait diff helpers, and physical-device queries.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use super::super::vulkan_generated::{
    SIZE64_VK_PHYSICAL_DEVICE_MEMORY_PROPERTIES, SIZE64_VK_PHYSICAL_DEVICE_PROPERTIES,
};
use super::{handles, host_symbol, VK_ERROR_MEMORY_MAP_FAILED, VK_ERROR_OUT_OF_HOST_MEMORY};
use crate::engine::runtime::{self, mem};

const VK_WHOLE_SIZE: u64 = u64::MAX;
const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: u32 = 0x0000_0004;
const VK_BUFFER_USAGE_GPU_WRITABLE: u32 = 0x0000_0002 | 0x0000_0020; // TRANSFER_DST | STORAGE_BUFFER
const VK_IMAGE_USAGE_GPU_WRITABLE: u32 = 0x0000_0002 | 0x0000_0008 | 0x0000_0010 | 0x0000_0020;
const MIN_SHADOW_ALIGNMENT: usize = 64;
const MAX_SHADOW_ALIGNMENT: usize = 65_536;
const LIMITS_MIN_MAP_ALIGNMENT_OFFSET64: usize = 296 + 304;

#[derive(Clone, Copy)]
struct MemoryRecord {
    size: u64,
    is_coherent: bool,
    gpu_writable: bool,
}

#[derive(Clone, Copy)]
struct PhysicalInfo {
    coherent_mask: u32,
    map_alignment: usize,
}

struct ActiveMapping {
    offset: u64,
    size: usize,
    host_pointer: usize,
    alloc_base: u32,
    guest_pointer: u32,
    is_coherent: bool,
    gpu_writable: bool,
    baseline: Vec<u8>,
}

type MappedEntry = Arc<Mutex<Option<ActiveMapping>>>;

#[derive(Default)]
struct MemoryState {
    physical_info: HashMap<usize, PhysicalInfo>,
    allocations: HashMap<(usize, u64), MemoryRecord>,
    buffer_writable: HashMap<(usize, u64), bool>,
    image_writable: HashMap<(usize, u64), bool>,
    mapped: HashMap<(usize, u64), MappedEntry>,
}

static STATE: Mutex<Option<MemoryState>> = Mutex::new(None);

/// Records a `vkAllocateMemory` allocation size and whether its memory type is host-coherent.
pub(super) fn record_allocation(device: usize, memory: u64, size: u64, memory_type_index: u32) {
    if device == 0 || memory == 0 {
        return;
    }
    let physical_info = physical_info_for_device(device);
    let is_coherent = memory_type_index < 32 && ((physical_info.coherent_mask >> memory_type_index) & 1) != 0;
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard.get_or_insert_with(MemoryState::default).allocations.insert(
        (device, memory),
        MemoryRecord {
            size,
            is_coherent,
            gpu_writable: false,
        },
    );
}

/// Records whether a created `VkBuffer` may be written by the GPU.
pub(super) fn record_buffer(device: usize, buffer: u64, usage: u32) {
    if device == 0 || buffer == 0 {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .buffer_writable
        .insert((device, buffer), (usage & VK_BUFFER_USAGE_GPU_WRITABLE) != 0);
}

/// Removes `VkBuffer` usage tracking on destroy.
pub(super) fn forget_buffer(device: usize, buffer: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.buffer_writable.remove(&(device, buffer));
    }
}

/// Records whether a created `VkImage` may be written by the GPU.
pub(super) fn record_image(device: usize, image: u64, usage: u32) {
    if device == 0 || image == 0 {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .image_writable
        .insert((device, image), (usage & VK_IMAGE_USAGE_GPU_WRITABLE) != 0);
}

/// Removes `VkImage` usage tracking on destroy.
pub(super) fn forget_image(device: usize, image: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.image_writable.remove(&(device, image));
    }
}

/// Propagates GPU-writable usage from a bound `VkBuffer` onto its backing `VkDeviceMemory`.
pub(super) fn note_buffer_bound(device: usize, buffer: u64, memory: u64) {
    if device == 0 || buffer == 0 || memory == 0 {
        return;
    }
    let mapped_entry = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        if !state.buffer_writable.get(&(device, buffer)).copied().unwrap_or(false) {
            return;
        }
        mark_allocation_writable(state, device, memory)
    };
    if let Some(entry) = mapped_entry {
        let mut lock = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = lock.as_mut() {
            active.gpu_writable = true;
        }
    }
}

/// Propagates GPU-writable usage from a bound `VkImage` onto its backing `VkDeviceMemory`.
pub(super) fn note_image_bound(device: usize, image: u64, memory: u64) {
    if device == 0 || image == 0 || memory == 0 {
        return;
    }
    let mapped_entry = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        if !state.image_writable.get(&(device, image)).copied().unwrap_or(false) {
            return;
        }
        mark_allocation_writable(state, device, memory)
    };
    if let Some(entry) = mapped_entry {
        let mut lock = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = lock.as_mut() {
            active.gpu_writable = true;
        }
    }
}

/// Creates an alignment-matched guest shadow buffer for `vkMapMemory` and snapshots host bytes.
pub(super) fn map_memory(device: usize, memory: u64, offset: u64, size: u64, flags: u32, out_pointer: u32) -> i32 {
    static MAP_SYMBOL: AtomicUsize = AtomicUsize::new(0);
    static UNMAP_SYMBOL: AtomicUsize = AtomicUsize::new(0);
    let raw_map = host_symbol(&MAP_SYMBOL, "vkMapMemory");
    if raw_map == 0 {
        return VK_ERROR_MEMORY_MAP_FAILED;
    }
    let record = {
        let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        guard
            .as_ref()
            .and_then(|state| state.allocations.get(&(device, memory)).copied())
    };
    let byte_length_u64 = if size == VK_WHOLE_SIZE {
        let Some(info) = record else {
            return VK_ERROR_MEMORY_MAP_FAILED;
        };
        info.size.saturating_sub(offset)
    } else {
        size
    };
    let Ok(byte_length) = u32::try_from(byte_length_u64) else {
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    };
    let physical_info = physical_info_for_device(device);
    let alignment = physical_info.map_alignment;
    let residue = (offset as usize) & (alignment - 1);
    let Some(alloc_length) = byte_length.checked_add(residue as u32) else {
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    };

    let mut host_pointer: *mut c_void = std::ptr::null_mut();
    let map_function: unsafe extern "C" fn(usize, u64, u64, u64, u32, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(raw_map) };
    let status = unsafe { map_function(device, memory, offset, size, flags, &mut host_pointer) };
    if status < 0 {
        return status;
    }
    if byte_length == 0 {
        if out_pointer != 0 {
            mem().write_u32(out_pointer, 0);
        }
        return status;
    }

    let info = record.unwrap_or(MemoryRecord {
        size: offset.saturating_add(byte_length_u64),
        is_coherent: true,
        gpu_writable: false,
    });
    let mut baseline = Vec::new();
    if info.is_coherent && baseline.try_reserve_exact(byte_length as usize).is_err() {
        call_host_unmap(&UNMAP_SYMBOL, device, memory);
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    let alloc_base = runtime::heap().memalign(alignment as u32, alloc_length);
    if alloc_base == 0 {
        call_host_unmap(&UNMAP_SYMBOL, device, memory);
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    let guest_pointer = alloc_base + residue as u32;
    let byte_count = byte_length as usize;
    unsafe {
        std::ptr::copy_nonoverlapping(host_pointer as *const u8, mem().host(guest_pointer), byte_count);
    }
    if info.is_coherent {
        baseline.resize(byte_count, 0);
        unsafe {
            std::ptr::copy_nonoverlapping(host_pointer as *const u8, baseline.as_mut_ptr(), byte_count);
        }
    }

    let entry = Arc::new(Mutex::new(Some(ActiveMapping {
        offset,
        size: byte_count,
        host_pointer: host_pointer as usize,
        alloc_base,
        guest_pointer,
        is_coherent: info.is_coherent,
        gpu_writable: info.gpu_writable,
        baseline,
    })));
    let previous = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        guard
            .get_or_insert_with(MemoryState::default)
            .mapped
            .insert((device, memory), entry)
    };
    if let Some(old_entry) = previous {
        let old = old_entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(active) = old {
            runtime::heap().free(active.alloc_base);
        }
    }
    if out_pointer != 0 {
        mem().write_u32(out_pointer, guest_pointer);
    }
    status
}

/// Flushes CPU-modified coherent bytes to host memory, calls host `vkUnmapMemory`, and frees shadow memory.
pub(super) fn unmap_memory(device: usize, memory: u64) {
    static UNMAP_SYMBOL: AtomicUsize = AtomicUsize::new(0);
    let entry = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        guard.as_mut().and_then(|state| state.mapped.remove(&(device, memory)))
    };
    if let Some(entry) = entry {
        let active = entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(mut active) = active {
            if active.is_coherent {
                diff_copy_guest_to_host(&mut active);
            }
            call_host_unmap(&UNMAP_SYMBOL, device, memory);
            runtime::heap().free(active.alloc_base);
            return;
        }
    }
    call_host_unmap(&UNMAP_SYMBOL, device, memory);
}

/// Copies explicitly flushed guest ranges into host mapped pointers before `vkFlushMappedMemoryRanges`.
pub(super) fn copy_ranges_guest_to_host(device: usize, ranges: &[(u64, u64, u64)]) {
    let entries = collect_range_entries(device, ranges);
    let memory = mem();
    for (entry, range_offset, range_size) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(active) = guard.as_mut() else {
            continue;
        };
        if let Some((local_start, copy_length)) = intersect_range(active, range_offset, range_size) {
            unsafe {
                let source = memory.host(active.guest_pointer).add(local_start);
                let destination = (active.host_pointer as *mut u8).add(local_start);
                std::ptr::copy_nonoverlapping(source, destination, copy_length);
                if active.baseline.len() == active.size {
                    std::ptr::copy_nonoverlapping(source, active.baseline.as_mut_ptr().add(local_start), copy_length);
                }
            }
        }
    }
}

/// Copies invalidated host ranges into guest shadow buffers after `vkInvalidateMappedMemoryRanges`.
pub(super) fn copy_ranges_host_to_guest(device: usize, ranges: &[(u64, u64, u64)]) {
    let entries = collect_range_entries(device, ranges);
    let memory = mem();
    for (entry, range_offset, range_size) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(active) = guard.as_mut() else {
            continue;
        };
        if let Some((local_start, copy_length)) = intersect_range(active, range_offset, range_size) {
            unsafe {
                let source = (active.host_pointer as *const u8).add(local_start);
                let destination = memory.host(active.guest_pointer).add(local_start);
                std::ptr::copy_nonoverlapping(source, destination, copy_length);
                if active.baseline.len() == active.size {
                    std::ptr::copy_nonoverlapping(source, active.baseline.as_mut_ptr().add(local_start), copy_length);
                }
            }
        }
    }
}

/// Pushes only CPU-modified bytes of `HOST_COHERENT` shadow buffers on `device` before GPU submission.
pub(super) fn sync_before_submit(device: usize) {
    let entries = collect_device_entries(device);
    for entry in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = guard.as_mut() {
            if active.is_coherent {
                diff_copy_guest_to_host(active);
            }
        }
    }
}

/// Pulls only GPU-modified bytes of writable `HOST_COHERENT` shadow buffers after GPU completion.
pub(super) fn sync_after_wait(device: usize) {
    let entries = collect_device_entries(device);
    for entry in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = guard.as_mut() {
            if active.is_coherent && active.gpu_writable {
                diff_copy_host_to_guest(active);
            }
        }
    }
}

/// Frees tracking and any active shadow buffer for `memory` on `vkFreeMemory`.
pub(super) fn forget_memory(device: usize, memory: u64) {
    let entry = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.allocations.remove(&(device, memory));
        state.mapped.remove(&(device, memory))
    };
    if let Some(entry) = entry {
        let active = entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(active) = active {
            runtime::heap().free(active.alloc_base);
        }
    }
}

/// Frees all tracking and active shadow buffers owned by `device` on `vkDestroyDevice`.
pub(super) fn cleanup_device(device: usize) {
    let entries: Vec<MappedEntry> = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.allocations.retain(|&(owner, _), _| owner != device);
        state.buffer_writable.retain(|&(owner, _), _| owner != device);
        state.image_writable.retain(|&(owner, _), _| owner != device);
        let mut removed = Vec::new();
        state.mapped.retain(|&(owner, _), entry| {
            if owner == device {
                removed.push(Arc::clone(entry));
                false
            } else {
                true
            }
        });
        removed
    };
    for entry in entries {
        let active = entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(active) = active {
            runtime::heap().free(active.alloc_base);
        }
    }
}

/// Removes cached physical-device memory properties for destroyed `VkPhysicalDevice` handles.
pub(super) fn forget_physical_devices(physicals: &[usize]) {
    if physicals.is_empty() {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = guard.as_mut() else {
        return;
    };
    for physical in physicals {
        state.physical_info.remove(physical);
    }
}

fn mark_allocation_writable(state: &mut MemoryState, device: usize, memory: u64) -> Option<MappedEntry> {
    if let Some(record) = state.allocations.get_mut(&(device, memory)) {
        record.gpu_writable = true;
    }
    state.mapped.get(&(device, memory)).cloned()
}

fn collect_device_entries(device: usize) -> Vec<MappedEntry> {
    if device == 0 {
        return Vec::new();
    }
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = guard.as_ref() else {
        return Vec::new();
    };
    state
        .mapped
        .iter()
        .filter(|&(&(owner, _), _)| owner == device)
        .map(|(_, entry)| Arc::clone(entry))
        .collect()
}

fn collect_range_entries(device: usize, ranges: &[(u64, u64, u64)]) -> Vec<(MappedEntry, u64, u64)> {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = guard.as_ref() else {
        return Vec::new();
    };
    ranges
        .iter()
        .filter_map(|&(memory, offset, size)| {
            state
                .mapped
                .get(&(device, memory))
                .map(|entry| (Arc::clone(entry), offset, size))
        })
        .collect()
}

fn call_host_unmap(symbol: &AtomicUsize, device: usize, memory: u64) {
    let raw_unmap = host_symbol(symbol, "vkUnmapMemory");
    if raw_unmap != 0 {
        let unmap_function: unsafe extern "C" fn(usize, u64) = unsafe { std::mem::transmute(raw_unmap) };
        unsafe { unmap_function(device, memory) };
    }
}

fn diff_copy_guest_to_host(active: &mut ActiveMapping) {
    let size = active.size;
    if size == 0 || active.host_pointer == 0 || active.baseline.len() != size {
        return;
    }
    let guest_bytes = unsafe { std::slice::from_raw_parts(mem().host(active.guest_pointer), size) };
    let host_bytes = unsafe { std::slice::from_raw_parts_mut(active.host_pointer as *mut u8, size) };
    let base_bytes = active.baseline.as_mut_slice();
    let chunks = size / 8;
    for chunk in 0..chunks {
        let offset = chunk * 8;
        let guest_word = unsafe { (guest_bytes.as_ptr().add(offset) as *const u64).read_unaligned() };
        let base_word = unsafe { (base_bytes.as_ptr().add(offset) as *const u64).read_unaligned() };
        if guest_word != base_word {
            for index in offset..offset + 8 {
                if guest_bytes[index] != base_bytes[index] {
                    host_bytes[index] = guest_bytes[index];
                    base_bytes[index] = guest_bytes[index];
                }
            }
        }
    }
    for index in chunks * 8..size {
        if guest_bytes[index] != base_bytes[index] {
            host_bytes[index] = guest_bytes[index];
            base_bytes[index] = guest_bytes[index];
        }
    }
}

fn diff_copy_host_to_guest(active: &mut ActiveMapping) {
    let size = active.size;
    if size == 0 || active.host_pointer == 0 || active.baseline.len() != size {
        return;
    }
    let guest_bytes = unsafe { std::slice::from_raw_parts_mut(mem().host(active.guest_pointer), size) };
    let host_bytes = unsafe { std::slice::from_raw_parts(active.host_pointer as *const u8, size) };
    let base_bytes = active.baseline.as_mut_slice();
    let chunks = size / 8;
    for chunk in 0..chunks {
        let offset = chunk * 8;
        let host_word = unsafe { (host_bytes.as_ptr().add(offset) as *const u64).read_unaligned() };
        let base_word = unsafe { (base_bytes.as_ptr().add(offset) as *const u64).read_unaligned() };
        if host_word != base_word {
            for index in offset..offset + 8 {
                let host_byte = host_bytes[index];
                let base_byte = base_bytes[index];
                if host_byte != base_byte && guest_bytes[index] == base_byte {
                    guest_bytes[index] = host_byte;
                    base_bytes[index] = host_byte;
                }
            }
        }
    }
    for index in chunks * 8..size {
        let host_byte = host_bytes[index];
        let base_byte = base_bytes[index];
        if host_byte != base_byte && guest_bytes[index] == base_byte {
            guest_bytes[index] = host_byte;
            base_bytes[index] = host_byte;
        }
    }
}

fn intersect_range(active: &ActiveMapping, range_offset: u64, range_size: u64) -> Option<(usize, usize)> {
    let mapped_end = active.offset.saturating_add(active.size as u64);
    let range_end = if range_size == VK_WHOLE_SIZE {
        mapped_end
    } else {
        range_offset.saturating_add(range_size)
    };
    let start = active.offset.max(range_offset);
    let end = mapped_end.min(range_end);
    if end <= start {
        return None;
    }
    Some(((start - active.offset) as usize, (end - start) as usize))
}

fn physical_info_for_device(device: usize) -> PhysicalInfo {
    let default_info = PhysicalInfo {
        coherent_mask: u32::MAX,
        map_alignment: MIN_SHADOW_ALIGNMENT,
    };
    let physical = handles::physical_for_device(device);
    if physical == 0 {
        return default_info;
    }
    {
        let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(&info) = guard.as_ref().and_then(|state| state.physical_info.get(&physical)) {
            return info;
        }
    }
    let coherent_mask = query_coherent_mask(physical);
    let map_alignment = query_map_alignment(physical);
    let info = PhysicalInfo {
        coherent_mask,
        map_alignment,
    };
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .physical_info
        .insert(physical, info);
    info
}

fn query_coherent_mask(physical: usize) -> u32 {
    static MEMORY_PROPERTIES_SYMBOL: AtomicUsize = AtomicUsize::new(0);
    let raw = host_symbol(&MEMORY_PROPERTIES_SYMBOL, "vkGetPhysicalDeviceMemoryProperties");
    if raw == 0 {
        return u32::MAX;
    }
    let mut buffer = [0u32; SIZE64_VK_PHYSICAL_DEVICE_MEMORY_PROPERTIES / 4];
    let function: unsafe extern "C" fn(usize, *mut c_void) = unsafe { std::mem::transmute(raw) };
    unsafe { function(physical, buffer.as_mut_ptr().cast()) };
    let count = buffer[0].min(32);
    let mut mask = 0u32;
    for index in 0..count {
        let flags = buffer[1 + index as usize * 2];
        if (flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT) != 0 {
            mask |= 1u32 << index;
        }
    }
    mask
}

fn query_map_alignment(physical: usize) -> usize {
    static PROPERTIES_SYMBOL: AtomicUsize = AtomicUsize::new(0);
    let raw = host_symbol(&PROPERTIES_SYMBOL, "vkGetPhysicalDeviceProperties");
    if raw == 0 {
        return MIN_SHADOW_ALIGNMENT;
    }
    let mut buffer = [0u64; SIZE64_VK_PHYSICAL_DEVICE_PROPERTIES / 8];
    let function: unsafe extern "C" fn(usize, *mut c_void) = unsafe { std::mem::transmute(raw) };
    unsafe { function(physical, buffer.as_mut_ptr().cast()) };
    let raw_alignment = buffer[LIMITS_MIN_MAP_ALIGNMENT_OFFSET64 / 8] as usize;
    raw_alignment
        .clamp(MIN_SHADOW_ALIGNMENT, MAX_SHADOW_ALIGNMENT)
        .next_power_of_two()
        .min(MAX_SHADOW_ALIGNMENT)
}

//! Vulkan `vkMapMemory` shadow guest buffers and dirty-page coherent CPU/GPU synchronization.
//!
//! Used by `super::special`, `super::special_memory`, `super::special_commands`, and
//! `super::special_data`. Uses `super::handles`, `super::host_symbol`, `super::memory_tracking`,
//! `super::super::vulkan_generated`, and `crate::engine::{runtime, virtual_memory, write_watch}`.
//!
//! Host Vulkan maps device memory at arbitrary 64-bit addresses outside the 32-bit guest address
//! space. Each `HOST_COHERENT` mapping receives a protected `memfd`-backed guest range paired with
//! a private host read-write alias and a hardware `WriteWatch` so submit sweeps copy only touched
//! pages while GPU readbacks scan only active shader-writable or submitted transfer sub-ranges.
//!
//! Main parts, in order: Vulkan constants, mapping state types, resource/command trackers,
//! map/unmap/flush/invalidate handlers, coherent submit/wait hooks, and cleanup helpers.

#[path = "memory_sync.rs"]
mod sync;

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use self::sync::{
    diff_ranges_host_to_guest, diff_slice_guest_to_host, diff_slice_host_to_guest, free_mapping, intersect_range,
    physical_info_for_device, release_shadow_storage, sync_guest_to_host,
};
use super::memory_tracking::{clip_intervals_to_mapping, MemoryTracker, VK_WHOLE_SIZE};
use super::{host_symbol, VK_ERROR_MEMORY_MAP_FAILED, VK_ERROR_OUT_OF_HOST_MEMORY};
use crate::engine::runtime::{self, mem};
use crate::engine::virtual_memory::{self, InternalAliasedRegion};
use crate::engine::write_watch::WriteWatch;

const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: u32 = 0x0000_0004;
const MIN_SHADOW_ALIGNMENT: usize = 64;
const MAX_SHADOW_ALIGNMENT: usize = 1_048_576;
const LIMITS_MIN_MAP_ALIGNMENT_OFFSET64: usize = 296 + 304;

#[derive(Clone, Copy)]
struct MemoryRecord {
    size: u64,
    is_coherent: bool,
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
    aliased_region: Option<InternalAliasedRegion>,
    residue: usize,
    guest_pointer: u32,
    is_coherent: bool,
    watch: Option<WriteWatch>,
    baseline: Vec<u8>,
}

impl ActiveMapping {
    fn shadow_pointer(&self) -> *mut u8 {
        if let Some(region) = self.aliased_region {
            unsafe { (region.host_alias as *mut u8).add(self.residue) }
        } else {
            mem().host(self.guest_pointer)
        }
    }
}

type MappedEntry = Arc<Mutex<Option<ActiveMapping>>>;

#[derive(Default)]
struct MemoryState {
    physical_info: HashMap<usize, PhysicalInfo>,
    allocations: HashMap<(usize, u64), MemoryRecord>,
    tracker: MemoryTracker,
    mapped: HashMap<(usize, u64), MappedEntry>,
}

static STATE: Mutex<Option<MemoryState>> = Mutex::new(None);

/// Runs a closure with mutable access to the global `MemoryTracker` under a single lock.
pub(super) fn with_tracker<R>(action: impl FnOnce(&mut MemoryTracker) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    action(&mut guard.get_or_insert_with(MemoryState::default).tracker)
}

/// Records a `vkAllocateMemory` allocation size and whether its memory type is host-coherent.
pub(super) fn record_allocation(device: usize, memory: u64, size: u64, memory_type_index: u32) {
    if device == 0 || memory == 0 {
        return;
    }
    let physical_info = physical_info_for_device(device);
    let is_coherent = memory_type_index < 32 && ((physical_info.coherent_mask >> memory_type_index) & 1) != 0;
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let state = guard.get_or_insert_with(MemoryState::default);
    state
        .allocations
        .insert((device, memory), MemoryRecord { size, is_coherent });
    state.tracker.record_allocation(device, memory, size);
}

/// Records a created `VkBuffer` size and usage flags for sub-range and transfer tracking.
pub(super) fn record_buffer(device: usize, buffer: u64, size: u64, usage: u32) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .tracker
        .record_buffer(device, buffer, size, usage);
}

/// Removes `VkBuffer` tracking and writable sub-ranges on destroy.
pub(super) fn forget_buffer(device: usize, buffer: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.tracker.forget_buffer(device, buffer);
    }
}

/// Records a created `VkImage` creation flags, tiling mode, and usage flags.
pub(super) fn record_image(device: usize, image: u64, flags: u32, tiling: u32, usage: u32) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .tracker
        .record_image(device, image, flags, tiling, usage);
}

/// Returns `(host_readable_writable, can_query_legacy_requirements)` for `image`.
pub(super) fn image_binding_properties(device: usize, image: u64) -> (bool, bool) {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .map(|state| state.tracker.image_binding_properties(device, image))
        .unwrap_or((false, false))
}

/// Removes `VkImage` tracking and writable sub-ranges on destroy.
pub(super) fn forget_image(device: usize, image: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.tracker.forget_image(device, image);
    }
}

/// Records a regular `vkBindBufferMemory` binding onto `memory` at `memory_offset`.
pub(super) fn note_buffer_bound(device: usize, buffer: u64, memory: u64, memory_offset: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .note_buffer_bound(device, buffer, memory, memory_offset, 0, None);
    }
}

/// Records a sparse `vkQueueBindSparse` buffer binding with explicit resource and memory offsets.
pub(super) fn note_buffer_sparse_bound(
    device: usize,
    buffer: u64,
    resource_offset: u64,
    size: u64,
    memory: u64,
    memory_offset: u64,
) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .note_buffer_bound(device, buffer, memory, memory_offset, resource_offset, Some(size));
    }
}

/// Records a host-readable GPU-writable `VkImage` binding onto `memory`.
pub(super) fn note_image_bound(device: usize, image: u64, memory: u64, memory_offset: u64, bound_size: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .note_image_bound(device, image, memory, memory_offset, bound_size);
    }
}

/// Records an explicit GPU transfer or query write targeting `buffer` on `command_buffer`.
pub(super) fn record_command_buffer_write(command_buffer: usize, buffer: u64, offset: u64, size: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .tracker
        .record_command_buffer_write(command_buffer, buffer, offset, size);
}

/// Links secondary command buffers executed via `vkCmdExecuteCommands` onto `primary`.
pub(super) fn record_command_buffer_children(primary: usize, secondaries: &[usize]) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .tracker
        .record_command_buffer_children(primary, secondaries);
}

/// Clears recorded writes and secondary links for reset or freed command buffers.
pub(super) fn clear_command_buffers(command_buffers: &[usize]) {
    if command_buffers.is_empty() {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.tracker.clear_command_buffers(command_buffers);
    }
}

/// Materializes submitted transfer writes and updates the fence sequence before `vkQueueSubmit`.
pub(super) fn record_queue_submit(device: usize, queue: usize, command_buffers: &[usize], fence: u64) -> u64 {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .get_or_insert_with(MemoryState::default)
        .tracker
        .record_queue_submit(device, queue, command_buffers, fence)
}

/// Rolls back a pre-registered `vkQueueSubmit` when the host driver rejects the submission.
pub(super) fn rollback_queue_submit(device: usize, submit_sequence: u64, fence: u64) {
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.tracker.rollback_queue_submit(device, submit_sequence, fence);
    }
}

/// Clears tracked submit sequences for reset or destroyed fences.
pub(super) fn forget_fences(device: usize, fences: &[u64]) {
    if fences.is_empty() {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state.tracker.forget_fences(device, fences);
    }
}

/// Returns the latest recorded submit sequence on `device` (captured before blocking waits).
pub(super) fn current_submit_sequence(device: usize) -> u64 {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard
        .as_ref()
        .map(|state| state.tracker.current_submit_sequence(device))
        .unwrap_or(0)
}

/// Creates an alignment-matched guest shadow buffer for `vkMapMemory` and snapshots host bytes once.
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
    });
    let page_size = virtual_memory::host_page_size();
    let (alloc_base, aliased_region) = if info.is_coherent {
        let arena_align = (alignment as u32).max(page_size);
        let rounded = alloc_length
            .checked_add(page_size - 1)
            .map(|value| value & !(page_size - 1));
        match rounded.and_then(|size| virtual_memory::reserve_internal_aliased(mem(), size, arena_align)) {
            Some(region) => (region.guest_base, Some(region)),
            None => (runtime::heap().memalign(alignment as u32, alloc_length), None),
        }
    } else {
        (runtime::heap().memalign(alignment as u32, alloc_length), None)
    };
    if alloc_base == 0 {
        call_host_unmap(&UNMAP_SYMBOL, device, memory);
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    let guest_pointer = alloc_base + residue as u32;
    let byte_count = byte_length as usize;
    let initial_shadow = if let Some(region) = aliased_region {
        unsafe { (region.host_alias as *mut u8).add(residue) }
    } else {
        mem().host(guest_pointer)
    };
    unsafe {
        std::ptr::copy_nonoverlapping(host_pointer as *const u8, initial_shadow, byte_count);
    }

    let mut baseline = Vec::new();
    if info.is_coherent {
        if baseline.try_reserve_exact(byte_count).is_err() {
            release_shadow_storage(alloc_base, aliased_region);
            call_host_unmap(&UNMAP_SYMBOL, device, memory);
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        // Copy from cached shadow RAM instead of reading uncached GPU memory a second time.
        let cached_snapshot = unsafe { std::slice::from_raw_parts(initial_shadow as *const u8, byte_count) };
        baseline.extend_from_slice(cached_snapshot);
    }
    let watch = aliased_region
        .and_then(|region| WriteWatch::register(mem().host(region.guest_base) as usize, region.size as usize));

    let entry = Arc::new(Mutex::new(Some(ActiveMapping {
        offset,
        size: byte_count,
        host_pointer: host_pointer as usize,
        alloc_base,
        aliased_region,
        residue,
        guest_pointer,
        is_coherent: info.is_coherent,
        watch,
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
            free_mapping(active);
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
    let (entry, writable_intervals) = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            call_host_unmap(&UNMAP_SYMBOL, device, memory);
            return;
        };
        let intervals = state.tracker.writable_ranges_for_memory(device, memory);
        (state.mapped.remove(&(device, memory)), intervals)
    };
    if let Some(entry) = entry {
        let active = entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(mut active) = active {
            if active.is_coherent {
                let local_writable = clip_intervals_to_mapping(&writable_intervals, active.offset, active.size);
                sync_guest_to_host(&mut active, false, &local_writable);
            }
            call_host_unmap(&UNMAP_SYMBOL, device, memory);
            free_mapping(active);
            return;
        }
    }
    call_host_unmap(&UNMAP_SYMBOL, device, memory);
}

/// Copies explicitly flushed guest ranges into host mapped pointers before `vkFlushMappedMemoryRanges`.
pub(super) fn copy_ranges_guest_to_host(device: usize, ranges: &[(u64, u64, u64)]) {
    let entries = collect_range_entries(device, ranges);
    for (entry, range_offset, range_size, overlaps_writable) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(active) = guard.as_mut() else {
            continue;
        };
        if let Some((local_start, copy_length)) = intersect_range(active, range_offset, range_size) {
            unsafe {
                let source = active.shadow_pointer().add(local_start) as *const u8;
                let destination = (active.host_pointer as *mut u8).add(local_start);
                if active.is_coherent && overlaps_writable && active.baseline.len() == active.size {
                    diff_slice_guest_to_host(
                        source,
                        destination,
                        active.baseline.as_mut_ptr().add(local_start),
                        copy_length,
                    );
                } else {
                    std::ptr::copy_nonoverlapping(source, destination, copy_length);
                    if active.baseline.len() == active.size {
                        std::ptr::copy_nonoverlapping(
                            source,
                            active.baseline.as_mut_ptr().add(local_start),
                            copy_length,
                        );
                    }
                }
            }
        }
    }
}

/// Copies invalidated host ranges into guest shadow buffers after `vkInvalidateMappedMemoryRanges`.
pub(super) fn copy_ranges_host_to_guest(device: usize, ranges: &[(u64, u64, u64)]) {
    let entries = collect_range_entries(device, ranges);
    for (entry, range_offset, range_size, overlaps_writable) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(active) = guard.as_mut() else {
            continue;
        };
        if let Some((local_start, copy_length)) = intersect_range(active, range_offset, range_size) {
            unsafe {
                let source = (active.host_pointer as *const u8).add(local_start);
                let destination = active.shadow_pointer().add(local_start);
                if active.is_coherent && overlaps_writable && active.baseline.len() == active.size {
                    diff_slice_host_to_guest(
                        source,
                        destination,
                        active.baseline.as_mut_ptr().add(local_start),
                        copy_length,
                    );
                } else {
                    std::ptr::copy_nonoverlapping(source, destination, copy_length);
                    if active.baseline.len() == active.size {
                        // Read from cached shadow destination rather than uncached GPU memory again.
                        std::ptr::copy_nonoverlapping(
                            destination as *const u8,
                            active.baseline.as_mut_ptr().add(local_start),
                            copy_length,
                        );
                    }
                }
            }
        }
    }
}

/// Pushes only CPU-modified pages/bytes of `HOST_COHERENT` shadow buffers on `device` before GPU submission.
pub(super) fn sync_before_submit(device: usize) {
    let entries = collect_device_entries_with_writable(device, false);
    for (entry, writable_intervals) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = guard.as_mut() {
            if active.is_coherent {
                let local_writable = clip_intervals_to_mapping(&writable_intervals, active.offset, active.size);
                sync_guest_to_host(active, true, &local_writable);
            }
        }
    }
}

/// Pulls active writable GPU sub-ranges after `vkDeviceWaitIdle` and retires completed transfers.
pub(super) fn sync_after_device_wait(device: usize, waited_sequence: u64) {
    let synced_sequence = sync_device_writable_ranges(device);
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .complete_device_wait(device, synced_sequence, waited_sequence);
    }
}

/// Pulls active writable GPU sub-ranges after `vkQueueWaitIdle` and retires completed queue transfers.
pub(super) fn sync_after_queue_wait(device: usize, queue: usize, waited_sequence: u64) {
    let synced_sequence = sync_device_writable_ranges(device);
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .complete_queue_wait(device, queue, synced_sequence, waited_sequence);
    }
}

/// Pulls active writable GPU sub-ranges after `vkWaitForFences` and retires confirmed fence transfers.
pub(super) fn sync_after_fences_wait(device: usize, fences: &[u64], wait_all: bool) {
    let synced_sequence = sync_device_writable_ranges(device);
    let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = guard.as_mut() {
        state
            .tracker
            .complete_fences_wait(device, fences, wait_all, synced_sequence);
    }
}

/// Pulls active writable GPU sub-ranges after `vkGetFenceStatus` returns `VK_SUCCESS`.
pub(super) fn sync_after_fence_status(device: usize, fence: u64) {
    sync_after_fences_wait(device, &[fence], true);
}

/// Frees tracking and any active shadow buffer for `memory` on `vkFreeMemory`.
pub(super) fn forget_memory(device: usize, memory: u64) {
    let entry = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.allocations.remove(&(device, memory));
        state.tracker.forget_memory(device, memory);
        state.mapped.remove(&(device, memory))
    };
    if let Some(entry) = entry {
        let active = entry.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        if let Some(active) = active {
            free_mapping(active);
        }
    }
}

/// Frees all tracking and active shadow buffers owned by `device` on `vkDestroyDevice`.
pub(super) fn cleanup_device(device: usize, command_buffers: &[usize]) {
    let entries: Vec<MappedEntry> = {
        let mut guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.allocations.retain(|&(owner, _), _| owner != device);
        state.tracker.cleanup_device(device, command_buffers);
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
            free_mapping(active);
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

fn sync_device_writable_ranges(device: usize) -> u64 {
    if device == 0 {
        return 0;
    }
    let (synced_sequence, entries) = {
        let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = guard.as_ref() else {
            return 0;
        };
        let sequence = state.tracker.current_submit_sequence(device);
        let mapped: Vec<(MappedEntry, Vec<(u64, u64)>)> = state
            .mapped
            .iter()
            .filter_map(|(&(owner, memory), entry)| {
                if owner != device {
                    return None;
                }
                let intervals = state.tracker.writable_ranges_for_memory(device, memory);
                if intervals.is_empty() {
                    return None;
                }
                Some((Arc::clone(entry), intervals))
            })
            .collect();
        (sequence, mapped)
    };
    for (entry, intervals) in entries {
        let mut guard = entry.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = guard.as_mut() {
            if active.is_coherent {
                let local_ranges = clip_intervals_to_mapping(&intervals, active.offset, active.size);
                diff_ranges_host_to_guest(active, &local_ranges);
            }
        }
    }
    synced_sequence
}

fn collect_device_entries_with_writable(device: usize, only_writable: bool) -> Vec<(MappedEntry, Vec<(u64, u64)>)> {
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
        .filter_map(|(&(owner, memory), entry)| {
            if owner != device {
                return None;
            }
            let intervals = state.tracker.writable_ranges_for_memory(device, memory);
            if only_writable && intervals.is_empty() {
                return None;
            }
            Some((Arc::clone(entry), intervals))
        })
        .collect()
}

fn collect_range_entries(device: usize, ranges: &[(u64, u64, u64)]) -> Vec<(MappedEntry, u64, u64, bool)> {
    let guard = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = guard.as_ref() else {
        return Vec::new();
    };
    ranges
        .iter()
        .filter_map(|&(memory, offset, size)| {
            let entry = state.mapped.get(&(device, memory))?;
            let range_end = if size == VK_WHOLE_SIZE {
                u64::MAX
            } else {
                offset.saturating_add(size)
            };
            let overlaps = state.tracker.range_overlaps_writable(device, memory, offset, range_end);
            Some((Arc::clone(entry), offset, size, overlaps))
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

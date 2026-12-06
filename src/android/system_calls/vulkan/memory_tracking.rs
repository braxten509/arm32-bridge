//! Exact sub-range and transfer-write tracking for Vulkan coherent shadow memory.
//!
//! Used by `super::memory` on Android and unit-tested directly on the host build. Uses only the
//! Rust standard library so all interval-merging, binding, and fence-retirement logic stays pure
//! and self-contained.
//!
//! Tracks exact bound memory intervals for shader-writable `VkBuffer` and host-readable
//! `VkImage` resources, ignores `VK_IMAGE_TILING_OPTIMAL` images that cannot be read via CPU
//! mapping, and tracks explicit transfer/query command-buffer writes for `TRANSFER_DST`-only
//! buffers so `vkWaitForFences` skips uncached readback scans on untouched upload slabs.
//!
//! Main parts, in order: helper submodules, Vulkan usage constants, tracker types, and
//! `MemoryTracker` public methods (interval math lives in `memory_intervals.rs`, descriptor sets
//! in `descriptor_tracking.rs`, and tests in `memory_tracking_tests.rs`).

#[path = "descriptor_tracking.rs"]
mod descriptors;
#[path = "memory_intervals.rs"]
mod intervals;

use std::collections::{HashMap, HashSet};

pub(super) use self::descriptors::DescriptorTracker;
#[cfg(target_os = "android")]
pub(super) use self::descriptors::{
    VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC,
    VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER,
};
pub(super) use self::intervals::{clip_intervals_to_mapping, overlaps_local_intervals};
use self::intervals::{insert_or_coalesce_pending_write, merge_intervals, replace_buffer_binding_span};

/// Sentinel length matching Vulkan's `VK_WHOLE_SIZE`.
pub(super) const VK_WHOLE_SIZE: u64 = u64::MAX;
/// `VK_IMAGE_TILING_OPTIMAL` uses opaque vendor layouts that cannot be read via `vkMapMemory`.
pub(super) const VK_IMAGE_TILING_OPTIMAL: u32 = 0;
/// `VK_IMAGE_CREATE_DISJOINT_BIT`: legacy `vkGetImageMemoryRequirements` is forbidden by VUID 01588.
const VK_IMAGE_CREATE_DISJOINT_BIT: u32 = 0x0000_0200;
/// `VK_BUFFER_USAGE_TRANSFER_DST_BIT`: GPU writes only happen via explicit transfer/query commands.
const VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT: u32 = 0x0000_0002;
/// Buffer usages that shaders can only write when bound via a `VkDescriptorSet`:
/// `STORAGE_TEXEL_BUFFER | STORAGE_BUFFER`.
const VK_BUFFER_USAGE_DESCRIPTOR_STORAGE: u32 = 0x0000_0008 | 0x0000_0020;
/// Buffer usages that pipelines can write without explicit descriptor or transfer tracking:
/// `TRANSFORM_FEEDBACK_BUFFER_EXT | TRANSFORM_FEEDBACK_COUNTER_BUFFER_EXT | SHADER_DEVICE_ADDRESS |
/// ACCELERATION_STRUCTURE_STORAGE_KHR`.
const VK_BUFFER_USAGE_ALWAYS_WRITABLE: u32 = 0x0000_0800 | 0x0000_1000 | 0x0002_0000 | 0x0010_0000;
/// Image usages that the GPU can write:
/// `TRANSFER_DST | STORAGE | COLOR_ATTACHMENT | DEPTH_STENCIL_ATTACHMENT`.
const VK_IMAGE_USAGE_GPU_WRITABLE: u32 = 0x0000_0002 | 0x0000_0008 | 0x0000_0010 | 0x0000_0020;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResourceOwner {
    Buffer(u64),
    Image(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ResourceRange {
    owner: ResourceOwner,
    start: u64,
    end: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BufferBinding {
    memory: u64,
    memory_offset: u64,
    buffer_offset: u64,
    size: u64,
}

#[derive(Default)]
struct BufferRecord {
    size: u64,
    usage: u32,
    bindings: Vec<BufferBinding>,
}

#[derive(Default)]
struct ImageRecord {
    host_readable_writable: bool,
    is_disjoint: bool,
    bound_memories: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RecordedBufferWrite {
    buffer: u64,
    offset: u64,
    size: u64,
}

#[derive(Default)]
struct CommandBufferRecord {
    writes: Vec<RecordedBufferWrite>,
    descriptor_sets: Vec<u64>,
    children: Vec<usize>,
}

#[derive(Clone, Copy)]
struct PendingTransferWrite {
    start: u64,
    end: u64,
    queue: usize,
    fence: u64,
    submit_sequence: u64,
    owner_buffer: u64,
    synced: bool,
}

#[derive(Clone, Copy)]
struct FenceSubmission {
    queue: usize,
    submit_sequence: u64,
}

#[derive(Default)]
struct AllocationWritableState {
    shader_ranges: Vec<ResourceRange>,
    pending_writes: Vec<PendingTransferWrite>,
}

/// Tracks writable memory sub-ranges and submitted GPU transfer writes across Vulkan devices.
#[derive(Default)]
pub(super) struct MemoryTracker {
    allocation_sizes: HashMap<(usize, u64), u64>,
    allocation_writable: HashMap<(usize, u64), AllocationWritableState>,
    buffers: HashMap<(usize, u64), BufferRecord>,
    images: HashMap<(usize, u64), ImageRecord>,
    descriptors: DescriptorTracker,
    commands: HashMap<usize, CommandBufferRecord>,
    device_submit_sequence: HashMap<usize, u64>,
    fence_submissions: HashMap<(usize, u64), FenceSubmission>,
}

impl MemoryTracker {
    /// Records the byte size of a `VkDeviceMemory` allocation.
    pub(super) fn record_allocation(&mut self, device: usize, memory: u64, size: u64) {
        if device == 0 || memory == 0 {
            return;
        }
        self.allocation_sizes.insert((device, memory), size);
    }

    /// Removes all writable ranges and pending writes for a freed `VkDeviceMemory`.
    pub(super) fn forget_memory(&mut self, device: usize, memory: u64) {
        self.allocation_sizes.remove(&(device, memory));
        self.allocation_writable.remove(&(device, memory));
    }

    /// Records a newly created `VkBuffer` size and usage flags.
    pub(super) fn record_buffer(&mut self, device: usize, buffer: u64, size: u64, usage: u32) {
        if device == 0 || buffer == 0 {
            return;
        }
        self.buffers.insert(
            (device, buffer),
            BufferRecord {
                size,
                usage,
                bindings: Vec::new(),
            },
        );
    }

    /// Removes `VkBuffer` metadata, shader-writable ranges, and synced fenceless pending writes.
    pub(super) fn forget_buffer(&mut self, device: usize, buffer: u64) {
        let Some(record) = self.buffers.remove(&(device, buffer)) else {
            return;
        };
        let mut memories: Vec<u64> = record.bindings.iter().map(|binding| binding.memory).collect();
        memories.sort_unstable();
        memories.dedup();
        for memory in memories {
            if let Some(state) = self.allocation_writable.get_mut(&(device, memory)) {
                state
                    .shader_ranges
                    .retain(|range| range.owner != ResourceOwner::Buffer(buffer));
                state.pending_writes.retain_mut(|pending| {
                    if pending.owner_buffer == buffer {
                        if pending.fence == 0 && pending.synced {
                            return false;
                        }
                        pending.owner_buffer = 0;
                    }
                    true
                });
                if state.shader_ranges.is_empty() && state.pending_writes.is_empty() {
                    self.allocation_writable.remove(&(device, memory));
                }
            }
        }
    }

    /// Records a bound `VkBuffer` sub-range (supporting regular bind, sparse rebind, and sparse unbind).
    pub(super) fn note_buffer_bound(
        &mut self,
        device: usize,
        buffer: u64,
        memory: u64,
        memory_offset: u64,
        buffer_offset: u64,
        bound_size: Option<u64>,
    ) {
        if device == 0 || buffer == 0 {
            return;
        }
        let Some(record) = self.buffers.get_mut(&(device, buffer)) else {
            return;
        };
        let size = bound_size.unwrap_or(record.size);
        if size == 0 {
            return;
        }
        let usage = record.usage;
        let is_always_writable = (usage & VK_BUFFER_USAGE_ALWAYS_WRITABLE) != 0;
        let is_descriptor_storage = (usage & VK_BUFFER_USAGE_DESCRIPTOR_STORAGE) != 0;
        let is_transfer_destination = (usage & VK_BUFFER_USAGE_TRANSFER_DESTINATION_BIT) != 0;
        if !is_always_writable && !is_descriptor_storage && !is_transfer_destination {
            return;
        }
        let affected_memories =
            replace_buffer_binding_span(&mut record.bindings, memory, memory_offset, buffer_offset, size);
        if is_always_writable {
            let remaining: Vec<BufferBinding> = record.bindings.clone();
            for affected in affected_memories {
                if let Some(state) = self.allocation_writable.get_mut(&(device, affected)) {
                    state
                        .shader_ranges
                        .retain(|range| range.owner != ResourceOwner::Buffer(buffer));
                    if state.shader_ranges.is_empty() && state.pending_writes.is_empty() {
                        self.allocation_writable.remove(&(device, affected));
                    }
                }
            }
            for binding in remaining {
                let end = binding.memory_offset.saturating_add(binding.size);
                let range = ResourceRange {
                    owner: ResourceOwner::Buffer(buffer),
                    start: binding.memory_offset,
                    end,
                };
                let state = self.allocation_writable.entry((device, binding.memory)).or_default();
                if !state.shader_ranges.contains(&range) {
                    state.shader_ranges.push(range);
                }
            }
        }
    }

    /// Records a newly created `VkImage` creation flags, tiling mode, and usage flags.
    pub(super) fn record_image(&mut self, device: usize, image: u64, flags: u32, tiling: u32, usage: u32) {
        if device == 0 || image == 0 {
            return;
        }
        let host_readable_writable = tiling != VK_IMAGE_TILING_OPTIMAL && (usage & VK_IMAGE_USAGE_GPU_WRITABLE) != 0;
        let is_disjoint = (flags & VK_IMAGE_CREATE_DISJOINT_BIT) != 0;
        self.images.insert(
            (device, image),
            ImageRecord {
                host_readable_writable,
                is_disjoint,
                bound_memories: Vec::new(),
            },
        );
    }

    /// Returns `(host_readable_writable, can_query_legacy_requirements)` for `image`.
    pub(super) fn image_binding_properties(&self, device: usize, image: u64) -> (bool, bool) {
        self.images
            .get(&(device, image))
            .map(|record| (record.host_readable_writable, !record.is_disjoint))
            .unwrap_or((false, false))
    }

    /// Removes `VkImage` metadata and any writable ranges owned by it.
    pub(super) fn forget_image(&mut self, device: usize, image: u64) {
        let Some(record) = self.images.remove(&(device, image)) else {
            return;
        };
        for memory in record.bound_memories {
            if let Some(state) = self.allocation_writable.get_mut(&(device, memory)) {
                state
                    .shader_ranges
                    .retain(|range| range.owner != ResourceOwner::Image(image));
                if state.shader_ranges.is_empty() && state.pending_writes.is_empty() {
                    self.allocation_writable.remove(&(device, memory));
                }
            }
        }
    }

    /// Records a bound memory sub-range for a host-readable GPU-writable `VkImage`.
    pub(super) fn note_image_bound(
        &mut self,
        device: usize,
        image: u64,
        memory: u64,
        memory_offset: u64,
        bound_size: u64,
    ) {
        if device == 0 || image == 0 || memory == 0 {
            return;
        }
        let Some(record) = self.images.get_mut(&(device, image)) else {
            return;
        };
        if !record.host_readable_writable {
            return;
        }
        if !record.bound_memories.contains(&memory) {
            record.bound_memories.push(memory);
        }
        let end = if bound_size == VK_WHOLE_SIZE {
            self.allocation_sizes
                .get(&(device, memory))
                .copied()
                .unwrap_or(VK_WHOLE_SIZE)
        } else {
            memory_offset.saturating_add(bound_size)
        };
        if end <= memory_offset {
            return;
        }
        let range = ResourceRange {
            owner: ResourceOwner::Image(image),
            start: memory_offset,
            end,
        };
        let state = self.allocation_writable.entry((device, memory)).or_default();
        if !state.shader_ranges.contains(&range) {
            state.shader_ranges.push(range);
        }
    }

    /// Returns mutable access to the descriptor-set and buffer-view storage tracker.
    pub(super) fn descriptors_mut(&mut self) -> &mut DescriptorTracker {
        &mut self.descriptors
    }

    /// Records descriptor sets bound on `command_buffer` via `vkCmdBindDescriptorSets`.
    pub(super) fn record_command_buffer_descriptor_sets(&mut self, command_buffer: usize, sets: &[u64]) {
        if command_buffer == 0 || sets.is_empty() {
            return;
        }
        let entry = self.commands.entry(command_buffer).or_default();
        for &set in sets {
            if set != 0 && !entry.descriptor_sets.contains(&set) {
                entry.descriptor_sets.push(set);
            }
        }
    }

    /// Records an explicit GPU transfer or query write targeting `buffer` on `command_buffer`.
    pub(super) fn record_command_buffer_write(&mut self, command_buffer: usize, buffer: u64, offset: u64, size: u64) {
        if command_buffer == 0 || buffer == 0 || size == 0 {
            return;
        }
        let entry = self.commands.entry(command_buffer).or_default();
        let write = RecordedBufferWrite { buffer, offset, size };
        if !entry.writes.contains(&write) {
            entry.writes.push(write);
        }
    }

    /// Links secondary command buffers executed via `vkCmdExecuteCommands` onto `primary`.
    pub(super) fn record_command_buffer_children(&mut self, primary: usize, secondaries: &[usize]) {
        if primary == 0 || secondaries.is_empty() {
            return;
        }
        let entry = self.commands.entry(primary).or_default();
        for &secondary in secondaries {
            if secondary != 0 && secondary != primary && !entry.children.contains(&secondary) {
                entry.children.push(secondary);
            }
        }
    }

    /// Clears recorded writes and secondary links for one or more reset/freed command buffers.
    pub(super) fn clear_command_buffers(&mut self, command_buffers: &[usize]) {
        for &command_buffer in command_buffers {
            self.commands.remove(&command_buffer);
        }
    }

    /// Registers a `vkQueueSubmit` before the host call so concurrent fence waits never miss writes.
    pub(super) fn record_queue_submit(
        &mut self,
        device: usize,
        queue: usize,
        command_buffers: &[usize],
        fence: u64,
    ) -> u64 {
        if device == 0 {
            return 0;
        }
        let sequence = self.device_submit_sequence.entry(device).or_insert(0);
        *sequence = sequence.saturating_add(1);
        let submit_sequence = *sequence;
        if fence != 0 {
            self.fence_submissions
                .insert((device, fence), FenceSubmission { queue, submit_sequence });
        }
        if command_buffers.is_empty() {
            return submit_sequence;
        }
        let mut stack: Vec<usize> = command_buffers.iter().copied().filter(|&handle| handle != 0).collect();
        let mut visited: HashSet<usize> = HashSet::with_capacity(stack.len());
        let mut recorded_writes: Vec<RecordedBufferWrite> = Vec::new();
        let mut bound_sets: Vec<u64> = Vec::new();
        while let Some(command_buffer) = stack.pop() {
            if !visited.insert(command_buffer) {
                continue;
            }
            if let Some(record) = self.commands.get(&command_buffer) {
                recorded_writes.extend_from_slice(&record.writes);
                bound_sets.extend_from_slice(&record.descriptor_sets);
                for &child in &record.children {
                    if !visited.contains(&child) {
                        stack.push(child);
                    }
                }
            }
        }
        bound_sets.sort_unstable();
        bound_sets.dedup();
        let mut descriptor_writes: Vec<(u64, u64, u64)> = Vec::new();
        for set in bound_sets {
            self.descriptors.collect_set_writes(device, set, &mut descriptor_writes);
        }
        for (buffer, offset, size) in descriptor_writes {
            recorded_writes.push(RecordedBufferWrite { buffer, offset, size });
        }
        for write in recorded_writes {
            let Some(buffer_record) = self.buffers.get(&(device, write.buffer)) else {
                continue;
            };
            if (buffer_record.usage & VK_BUFFER_USAGE_ALWAYS_WRITABLE) != 0 {
                // Always-writable buffers are already covered across their full bound range.
                continue;
            }
            let write_end = if write.size == VK_WHOLE_SIZE {
                buffer_record.size
            } else {
                write.offset.saturating_add(write.size).min(buffer_record.size)
            };
            if write_end <= write.offset {
                continue;
            }
            for &binding in &buffer_record.bindings {
                let binding_end = binding.buffer_offset.saturating_add(binding.size);
                let overlap_start = write.offset.max(binding.buffer_offset);
                let overlap_end = write_end.min(binding_end);
                if overlap_end <= overlap_start {
                    continue;
                }
                let memory_start = binding
                    .memory_offset
                    .saturating_add(overlap_start - binding.buffer_offset);
                let memory_end = memory_start.saturating_add(overlap_end - overlap_start);
                let state = self.allocation_writable.entry((device, binding.memory)).or_default();
                insert_or_coalesce_pending_write(
                    &mut state.pending_writes,
                    PendingTransferWrite {
                        start: memory_start,
                        end: memory_end,
                        queue,
                        fence,
                        submit_sequence,
                        owner_buffer: write.buffer,
                        synced: false,
                    },
                );
            }
        }
        submit_sequence
    }

    /// Rolls back a failed `vkQueueSubmit` registration so rejected submissions do not stick.
    pub(super) fn rollback_queue_submit(&mut self, device: usize, submit_sequence: u64, fence: u64) {
        if device == 0 || submit_sequence == 0 {
            return;
        }
        if fence != 0 {
            if let Some(submission) = self.fence_submissions.get(&(device, fence)) {
                if submission.submit_sequence == submit_sequence {
                    self.fence_submissions.remove(&(device, fence));
                }
            }
        }
        self.allocation_writable.retain(|&(owner, _), state| {
            if owner != device {
                return true;
            }
            state
                .pending_writes
                .retain(|pending| pending.submit_sequence != submit_sequence);
            !(state.shader_ranges.is_empty() && state.pending_writes.is_empty())
        });
    }

    /// Clears recorded submit sequences for reset or destroyed fences.
    pub(super) fn forget_fences(&mut self, device: usize, fences: &[u64]) {
        for &fence in fences {
            if fence != 0 {
                self.fence_submissions.remove(&(device, fence));
            }
        }
    }

    /// Returns the latest recorded submit sequence for `device`.
    pub(super) fn current_submit_sequence(&self, device: usize) -> u64 {
        self.device_submit_sequence.get(&device).copied().unwrap_or(0)
    }

    /// Returns sorted, merged `[start, end)` device-memory intervals that may hold GPU writes.
    pub(super) fn writable_ranges_for_memory(&self, device: usize, memory: u64) -> Vec<(u64, u64)> {
        let Some(state) = self.allocation_writable.get(&(device, memory)) else {
            return Vec::new();
        };
        let mut intervals: Vec<(u64, u64)> = Vec::with_capacity(state.shader_ranges.len() + state.pending_writes.len());
        for range in &state.shader_ranges {
            if range.end > range.start {
                intervals.push((range.start, range.end));
            }
        }
        for pending in &state.pending_writes {
            if pending.end > pending.start {
                intervals.push((pending.start, pending.end));
            }
        }
        merge_intervals(intervals)
    }

    /// Returns true if `[start, end)` overlaps any active shader-writable or pending transfer range.
    pub(super) fn range_overlaps_writable(&self, device: usize, memory: u64, start: u64, end: u64) -> bool {
        if end <= start {
            return false;
        }
        let Some(state) = self.allocation_writable.get(&(device, memory)) else {
            return false;
        };
        state
            .shader_ranges
            .iter()
            .any(|range| range.start < end && start < range.end)
            || state
                .pending_writes
                .iter()
                .any(|pending| pending.start < end && start < pending.end)
    }

    /// Retires pending transfer writes completed by `vkDeviceWaitIdle`.
    pub(super) fn complete_device_wait(&mut self, device: usize, synced_sequence: u64, waited_sequence: u64) {
        let retire_limit = synced_sequence.min(waited_sequence);
        self.retire_device_pending(device, |_| false, |pending| pending.submit_sequence <= retire_limit);
    }

    /// Retires pending transfer writes on `queue` completed by `vkQueueWaitIdle`.
    pub(super) fn complete_queue_wait(
        &mut self,
        device: usize,
        queue: usize,
        synced_sequence: u64,
        waited_sequence: u64,
    ) {
        let retire_limit = synced_sequence.min(waited_sequence);
        self.retire_device_pending(
            device,
            |_| false,
            |pending| pending.queue == queue && pending.submit_sequence <= retire_limit,
        );
    }

    /// Marks same-queue fenceless writes synced and retires writes confirmed by `vkWaitForFences`.
    pub(super) fn complete_fences_wait(&mut self, device: usize, fences: &[u64], wait_all: bool, synced_sequence: u64) {
        let can_retire_fences = wait_all || fences.len() == 1;
        let signaled: Vec<(u64, FenceSubmission)> = if can_retire_fences {
            fences
                .iter()
                .filter_map(|&fence| {
                    if fence == 0 {
                        return None;
                    }
                    self.fence_submissions.get(&(device, fence)).copied().map(|submission| {
                        (
                            fence,
                            FenceSubmission {
                                queue: submission.queue,
                                submit_sequence: submission.submit_sequence.min(synced_sequence),
                            },
                        )
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.retire_device_pending(
            device,
            |pending| {
                pending.fence == 0
                    && signaled.iter().any(|&(_, submission)| {
                        pending.queue == submission.queue && pending.submit_sequence <= submission.submit_sequence
                    })
            },
            |pending| {
                pending.fence != 0
                    && signaled.iter().any(|&(fence, submission)| {
                        pending.fence == fence && pending.submit_sequence <= submission.submit_sequence
                    })
            },
        );
    }

    /// Removes all tracking state owned by `device` on `vkDestroyDevice`.
    pub(super) fn cleanup_device(&mut self, device: usize, command_buffers: &[usize]) {
        self.allocation_sizes.retain(|&(owner, _), _| owner != device);
        self.allocation_writable.retain(|&(owner, _), _| owner != device);
        self.buffers.retain(|&(owner, _), _| owner != device);
        self.images.retain(|&(owner, _), _| owner != device);
        self.descriptors.cleanup_device(device);
        self.device_submit_sequence.remove(&device);
        self.fence_submissions.retain(|&(owner, _), _| owner != device);
        self.clear_command_buffers(command_buffers);
    }

    fn retire_device_pending<M, R>(&mut self, device: usize, should_mark_synced: M, should_retire: R)
    where
        M: Fn(&PendingTransferWrite) -> bool,
        R: Fn(&PendingTransferWrite) -> bool,
    {
        self.allocation_writable.retain(|&(owner, _), state| {
            if owner != device {
                return true;
            }
            state.pending_writes.retain_mut(|pending| {
                if should_mark_synced(pending) {
                    pending.synced = true;
                }
                !should_retire(pending)
            });
            !(state.shader_ranges.is_empty() && state.pending_writes.is_empty())
        });
    }
}

#[cfg(test)]
#[path = "memory_tracking_tests.rs"]
mod tests;

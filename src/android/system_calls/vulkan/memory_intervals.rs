//! Interval clipping, merging, and binding-span helpers for Vulkan coherent memory tracking.
//!
//! Included as a private submodule of `super` (`memory_tracking.rs`). Uses `super::{BufferBinding,
//! PendingTransferWrite}` to update sparse buffer bindings, coalesce same-submit transfer writes,
//! and clip or merge device-memory byte ranges for shadow synchronization.
//!
//! Main parts, in order: mapping clip/overlap queries, sparse binding span replacement,
//! pending-write coalescing, and sorted interval merging.

use super::{BufferBinding, PendingTransferWrite};

/// Clips merged device-memory intervals to `[mapping_offset, mapping_offset + mapping_size)` as local slices.
pub(in crate::android::system_calls::vulkan) fn clip_intervals_to_mapping(
    intervals: &[(u64, u64)],
    mapping_offset: u64,
    mapping_size: usize,
) -> Vec<(usize, usize)> {
    let mapping_end = mapping_offset.saturating_add(mapping_size as u64);
    let mut local = Vec::new();
    for &(start, end) in intervals {
        let clipped_start = start.max(mapping_offset);
        let clipped_end = end.min(mapping_end);
        if clipped_end > clipped_start {
            local.push((
                (clipped_start - mapping_offset) as usize,
                (clipped_end - clipped_start) as usize,
            ));
        }
    }
    local
}

/// Returns true if `[start, end)` overlaps any sorted local interval `(interval_start, interval_length)`.
pub(in crate::android::system_calls::vulkan) fn overlaps_local_intervals(
    intervals: &[(usize, usize)],
    start: usize,
    end: usize,
) -> bool {
    intervals
        .iter()
        .any(|&(interval_start, interval_length)| interval_start < end && start < interval_start + interval_length)
}

/// Replaces or trims existing `BufferBinding` spans overlapping `[buffer_offset, buffer_offset + size)`.
pub(super) fn replace_buffer_binding_span(
    bindings: &mut Vec<BufferBinding>,
    memory: u64,
    memory_offset: u64,
    buffer_offset: u64,
    size: u64,
) -> Vec<u64> {
    let replace_end = buffer_offset.saturating_add(size);
    let mut affected_memories = Vec::new();
    let mut updated_bindings = Vec::with_capacity(bindings.len() + 1);
    for existing in bindings.drain(..) {
        let existing_end = existing.buffer_offset.saturating_add(existing.size);
        if existing_end <= buffer_offset || existing.buffer_offset >= replace_end {
            updated_bindings.push(existing);
            continue;
        }
        if !affected_memories.contains(&existing.memory) {
            affected_memories.push(existing.memory);
        }
        if existing.buffer_offset < buffer_offset {
            updated_bindings.push(BufferBinding {
                memory: existing.memory,
                memory_offset: existing.memory_offset,
                buffer_offset: existing.buffer_offset,
                size: buffer_offset - existing.buffer_offset,
            });
        }
        if existing_end > replace_end {
            let right_shift = replace_end - existing.buffer_offset;
            updated_bindings.push(BufferBinding {
                memory: existing.memory,
                memory_offset: existing.memory_offset.saturating_add(right_shift),
                buffer_offset: replace_end,
                size: existing_end - replace_end,
            });
        }
    }
    if memory != 0 {
        updated_bindings.push(BufferBinding {
            memory,
            memory_offset,
            buffer_offset,
            size,
        });
        if !affected_memories.contains(&memory) {
            affected_memories.push(memory);
        }
    }
    *bindings = updated_bindings;
    affected_memories
}

/// Inserts a pending transfer write, coalescing touching slices from the exact same submission.
pub(super) fn insert_or_coalesce_pending_write(
    entries: &mut Vec<PendingTransferWrite>,
    mut incoming: PendingTransferWrite,
) {
    let mut index = 0usize;
    while index < entries.len() {
        let existing = entries[index];
        // Never coalesce entries from different submits so rollback and fence retirement stay exact.
        let same_submit = existing.queue == incoming.queue
            && existing.fence == incoming.fence
            && existing.owner_buffer == incoming.owner_buffer
            && existing.submit_sequence == incoming.submit_sequence;
        let touches = existing.start <= incoming.end && incoming.start <= existing.end;
        if same_submit && touches {
            incoming.start = incoming.start.min(existing.start);
            incoming.end = incoming.end.max(existing.end);
            entries.swap_remove(index);
        } else {
            index += 1;
        }
    }
    entries.push(incoming);
}

/// Sorts and merges overlapping or adjacent `[start, end)` device-memory intervals.
pub(super) fn merge_intervals(mut intervals: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    if intervals.len() <= 1 {
        return intervals;
    }
    intervals.sort_unstable_by_key(|&(start, _)| start);
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(intervals.len());
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

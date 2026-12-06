//! Descriptor-set and buffer-view storage tracking for Vulkan coherent memory readbacks.
//!
//! Included as a private submodule of `super` (`memory_tracking.rs`). Uses only the Rust standard
//! library so descriptor-set slot tracking, copies, and pool cleanup stay pure and host-testable.
//!
//! Tracks `VkBufferView` ranges and `VkDescriptorSet` slots holding `STORAGE_BUFFER`,
//! `STORAGE_BUFFER_DYNAMIC`, or `STORAGE_TEXEL_BUFFER` descriptors so `STORAGE_BUFFER`-flagged
//! upload pools are only synced when actually bound to a shader via `vkCmdBindDescriptorSets`.
//!
//! Main parts, in order: descriptor type constants, descriptor/view record types, and
//! `DescriptorTracker` methods.

use std::collections::{HashMap, HashSet};

use super::VK_WHOLE_SIZE;

/// Vulkan `VkDescriptorType` values that permit shader writes into a `VkBuffer`.
#[cfg(target_os = "android")]
pub(in crate::android::system_calls::vulkan) const VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER: u32 = 5;
#[cfg(target_os = "android")]
pub(in crate::android::system_calls::vulkan) const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: u32 = 7;
#[cfg(target_os = "android")]
pub(in crate::android::system_calls::vulkan) const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER_DYNAMIC: u32 = 9;

#[derive(Clone, Copy, PartialEq, Eq)]
struct BufferViewRecord {
    buffer: u64,
    offset: u64,
    range: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DescriptorBufferSlot {
    buffer: u64,
    offset: u64,
    range: u64,
    dynamic: bool,
    from_multi_element_write: bool,
}

/// Tracks `VkBufferView` ranges and storage-buffer slots across live `VkDescriptorSet` handles.
#[derive(Default)]
pub(in crate::android::system_calls::vulkan) struct DescriptorTracker {
    buffer_views: HashMap<(usize, u64), BufferViewRecord>,
    pool_sets: HashMap<(usize, u64), HashSet<u64>>,
    set_slots: HashMap<(usize, u64), HashMap<(u32, u32), DescriptorBufferSlot>>,
}

impl DescriptorTracker {
    /// Records a created `VkBufferView`'s backing buffer, byte offset, and byte range.
    pub(in crate::android::system_calls::vulkan) fn record_buffer_view(
        &mut self,
        device: usize,
        view: u64,
        buffer: u64,
        offset: u64,
        range: u64,
    ) {
        if device == 0 || view == 0 || buffer == 0 {
            return;
        }
        self.buffer_views
            .insert((device, view), BufferViewRecord { buffer, offset, range });
    }

    /// Removes `VkBufferView` metadata on destroy.
    pub(in crate::android::system_calls::vulkan) fn forget_buffer_view(&mut self, device: usize, view: u64) {
        self.buffer_views.remove(&(device, view));
    }

    /// Registers newly allocated `VkDescriptorSet` handles under `pool` and clears any stale slots.
    pub(in crate::android::system_calls::vulkan) fn register_descriptor_sets(
        &mut self,
        device: usize,
        pool: u64,
        sets: &[u64],
    ) {
        if device == 0 || pool == 0 || sets.is_empty() {
            return;
        }
        let owned = self.pool_sets.entry((device, pool)).or_default();
        for &set in sets {
            if set != 0 {
                owned.insert(set);
                self.set_slots.remove(&(device, set));
            }
        }
    }

    /// Clears explicitly freed `VkDescriptorSet` handles from `pool`.
    pub(in crate::android::system_calls::vulkan) fn forget_descriptor_sets(
        &mut self,
        device: usize,
        pool: u64,
        sets: &[u64],
    ) {
        if let Some(owned) = self.pool_sets.get_mut(&(device, pool)) {
            for &set in sets {
                owned.remove(&set);
            }
        }
        for &set in sets {
            self.set_slots.remove(&(device, set));
        }
    }

    /// Clears all `VkDescriptorSet` slots allocated from `pool` on `vkResetDescriptorPool` or destroy.
    pub(in crate::android::system_calls::vulkan) fn reset_descriptor_pool(
        &mut self,
        device: usize,
        pool: u64,
        remove_pool: bool,
    ) {
        let removed = if remove_pool {
            self.pool_sets.remove(&(device, pool))
        } else {
            self.pool_sets.get_mut(&(device, pool)).map(std::mem::take)
        };
        if let Some(sets) = removed {
            for set in sets {
                self.set_slots.remove(&(device, set));
            }
        }
    }

    /// Sets a storage-buffer descriptor slot inside `descriptor_set`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::android::system_calls::vulkan) fn set_storage_buffer_slot(
        &mut self,
        device: usize,
        descriptor_set: u64,
        binding: u32,
        array_element: u32,
        buffer: u64,
        offset: u64,
        range: u64,
        dynamic: bool,
        from_multi_element_write: bool,
    ) {
        if device == 0 || descriptor_set == 0 {
            return;
        }
        if buffer == 0 {
            self.clear_slot(device, descriptor_set, binding, array_element);
            return;
        }
        self.set_slots.entry((device, descriptor_set)).or_default().insert(
            (binding, array_element),
            DescriptorBufferSlot {
                buffer,
                offset,
                range,
                dynamic,
                from_multi_element_write,
            },
        );
    }

    /// Sets a storage-texel-buffer descriptor slot by resolving `view` against tracked `VkBufferView`s.
    pub(in crate::android::system_calls::vulkan) fn set_storage_texel_slot(
        &mut self,
        device: usize,
        descriptor_set: u64,
        binding: u32,
        array_element: u32,
        view: u64,
        from_multi_element_write: bool,
    ) {
        if device == 0 || descriptor_set == 0 {
            return;
        }
        let Some(record) = self.buffer_views.get(&(device, view)).copied() else {
            self.clear_slot(device, descriptor_set, binding, array_element);
            return;
        };
        self.set_storage_buffer_slot(
            device,
            descriptor_set,
            binding,
            array_element,
            record.buffer,
            record.offset,
            record.range,
            false,
            from_multi_element_write,
        );
    }

    /// Removes a descriptor slot when overwritten by a non-storage descriptor type.
    pub(in crate::android::system_calls::vulkan) fn clear_slot(
        &mut self,
        device: usize,
        descriptor_set: u64,
        binding: u32,
        array_element: u32,
    ) {
        if let Some(slots) = self.set_slots.get_mut(&(device, descriptor_set)) {
            slots.remove(&(binding, array_element));
            if slots.is_empty() {
                self.set_slots.remove(&(device, descriptor_set));
            }
        }
    }

    /// Copies storage-buffer descriptor slots per `VkCopyDescriptorSet`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::android::system_calls::vulkan) fn copy_slots(
        &mut self,
        device: usize,
        source_set: u64,
        source_binding: u32,
        source_array_element: u32,
        destination_set: u64,
        destination_binding: u32,
        destination_array_element: u32,
        descriptor_count: u32,
    ) {
        if device == 0 || destination_set == 0 || descriptor_count == 0 {
            return;
        }
        let copied: Vec<Option<DescriptorBufferSlot>> = (0..descriptor_count)
            .map(|index| {
                let source_element = source_array_element.saturating_add(index);
                self.set_slots
                    .get(&(device, source_set))
                    .and_then(|slots| slots.get(&(source_binding, source_element)).copied())
            })
            .collect();
        let mut spilled: Vec<DescriptorBufferSlot> = Vec::new();
        if copied.iter().any(Option::is_none) {
            if let Some(source_slots) = self.set_slots.get(&(device, source_set)) {
                for (&(binding, _), &slot) in source_slots {
                    if slot.from_multi_element_write && binding <= source_binding && !spilled.contains(&slot) {
                        spilled.push(slot);
                    }
                }
            }
        }
        let multi_element_copy = descriptor_count > 1;
        for (index, slot) in copied.into_iter().enumerate() {
            let destination_element = destination_array_element.saturating_add(index as u32);
            if let Some(value) = slot {
                self.set_storage_buffer_slot(
                    device,
                    destination_set,
                    destination_binding,
                    destination_element,
                    value.buffer,
                    value.offset,
                    value.range,
                    value.dynamic,
                    value.from_multi_element_write || multi_element_copy,
                );
            } else {
                self.clear_slot(device, destination_set, destination_binding, destination_element);
            }
        }
        for (spill_index, value) in spilled.into_iter().enumerate() {
            let spill_element = u32::MAX - spill_index as u32;
            self.set_storage_buffer_slot(
                device,
                destination_set,
                destination_binding,
                spill_element,
                value.buffer,
                value.offset,
                value.range,
                value.dynamic,
                true,
            );
        }
    }

    /// Appends all `(buffer, offset, write_size)` ranges reachable through `descriptor_set`.
    pub(super) fn collect_set_writes(&self, device: usize, descriptor_set: u64, output: &mut Vec<(u64, u64, u64)>) {
        let Some(slots) = self.set_slots.get(&(device, descriptor_set)) else {
            return;
        };
        for &slot in slots.values() {
            // Dynamic storage buffers can shift forward by arbitrary non-negative dynamic offsets.
            let write_size = if slot.dynamic { VK_WHOLE_SIZE } else { slot.range };
            output.push((slot.buffer, slot.offset, write_size));
        }
    }

    /// Removes all buffer views, descriptor pools, and descriptor sets owned by `device`.
    pub(super) fn cleanup_device(&mut self, device: usize) {
        self.buffer_views.retain(|&(owner, _), _| owner != device);
        self.pool_sets.retain(|&(owner, _), _| owner != device);
        self.set_slots.retain(|&(owner, _), _| owner != device);
    }
}

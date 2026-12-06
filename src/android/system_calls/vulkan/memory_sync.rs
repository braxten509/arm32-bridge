//! Dirty-page synchronization and physical-device memory queries for Vulkan shadow buffers.
//!
//! Included as a private submodule of `super` (`crate::android::system_calls::vulkan::memory`).
//! Uses `super` state/types, `super::super::memory_tracking`, `crate::engine::{runtime,
//! virtual_memory}`, and `super::super::{handles, host_symbol, vulkan_generated}`.
//!
//! Main parts, in order: shadow storage cleanup, dirty-page CPU-to-GPU upload and GPU-to-CPU
//! readback diff helpers, range intersection, and physical-device memory property queries.

use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;

use super::super::super::vulkan_generated::{
    SIZE64_VK_PHYSICAL_DEVICE_MEMORY_PROPERTIES, SIZE64_VK_PHYSICAL_DEVICE_PROPERTIES,
};
use super::super::memory_tracking::{overlaps_local_intervals, VK_WHOLE_SIZE};
use super::super::{handles, host_symbol};
use super::{
    ActiveMapping, MemoryState, PhysicalInfo, LIMITS_MIN_MAP_ALIGNMENT_OFFSET64, MAX_SHADOW_ALIGNMENT,
    MIN_SHADOW_ALIGNMENT, STATE, VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
};
use crate::engine::runtime::{self, mem};
use crate::engine::virtual_memory::{self, InternalAliasedRegion};

pub(super) fn release_shadow_storage(alloc_base: u32, aliased_region: Option<InternalAliasedRegion>) {
    if let Some(region) = aliased_region {
        virtual_memory::release_internal_aliased(mem(), region);
    } else {
        runtime::heap().free(alloc_base);
    }
}

pub(super) fn free_mapping(mut active: ActiveMapping) {
    // Disarm and unregister the `SIGSEGV` watch before releasing the shadow pages.
    drop(active.watch.take());
    release_shadow_storage(active.alloc_base, active.aliased_region);
}

pub(super) fn sync_guest_to_host(active: &mut ActiveMapping, rearm: bool, writable_local: &[(usize, usize)]) {
    let size = active.size;
    if size == 0 || active.host_pointer == 0 {
        return;
    }
    let shadow_base = active.shadow_pointer() as *const u8;
    let host_base = active.host_pointer as *mut u8;
    let has_baseline = active.baseline.len() == size;
    let base_pointer = active.baseline.as_mut_ptr();
    let Some(watch) = active.watch.as_ref() else {
        if has_baseline {
            unsafe { diff_slice_guest_to_host(shadow_base, host_base, base_pointer, size) };
        }
        return;
    };
    let residue = active.residue;
    watch.drain_dirty_pages(rearm, |watch_offset, watch_length| {
        let start = watch_offset.max(residue).saturating_sub(residue);
        let end = watch_offset
            .saturating_add(watch_length)
            .saturating_sub(residue)
            .min(size);
        if end <= start {
            return;
        }
        let span = end - start;
        if has_baseline && overlaps_local_intervals(writable_local, start, end) {
            unsafe {
                diff_slice_guest_to_host(
                    shadow_base.add(start),
                    host_base.add(start),
                    base_pointer.add(start),
                    span,
                );
            }
        } else {
            unsafe {
                std::ptr::copy_nonoverlapping(shadow_base.add(start), host_base.add(start), span);
                if has_baseline {
                    std::ptr::copy_nonoverlapping(shadow_base.add(start), base_pointer.add(start), span);
                }
            }
        }
    });
}

pub(super) unsafe fn diff_slice_guest_to_host(guest: *const u8, host: *mut u8, base: *mut u8, size: usize) {
    let chunks = size / 8;
    for chunk in 0..chunks {
        let offset = chunk * 8;
        let guest_word = (guest.add(offset) as *const u64).read_unaligned();
        let base_word = (base.add(offset) as *const u64).read_unaligned();
        if guest_word != base_word {
            for index in offset..offset + 8 {
                let value = guest.add(index).read();
                if value != base.add(index).read() {
                    host.add(index).write(value);
                    base.add(index).write(value);
                }
            }
        }
    }
    for index in chunks * 8..size {
        let value = guest.add(index).read();
        if value != base.add(index).read() {
            host.add(index).write(value);
            base.add(index).write(value);
        }
    }
}

pub(super) unsafe fn diff_slice_host_to_guest(host: *const u8, shadow: *mut u8, base: *mut u8, size: usize) {
    // 16-byte loads pair naturally into AArch64 `ldp`, doubling uncached GPU readback throughput.
    let chunks = size / 16;
    for chunk in 0..chunks {
        let offset = chunk * 16;
        let host_word = (host.add(offset) as *const u128).read_unaligned();
        let base_word = (base.add(offset) as *const u128).read_unaligned();
        if host_word != base_word {
            for index in offset..offset + 16 {
                let host_byte = host.add(index).read();
                let base_byte = base.add(index).read();
                if host_byte != base_byte && shadow.add(index).read() == base_byte {
                    shadow.add(index).write(host_byte);
                    base.add(index).write(host_byte);
                }
            }
        }
    }
    for index in chunks * 16..size {
        let host_byte = host.add(index).read();
        let base_byte = base.add(index).read();
        if host_byte != base_byte && shadow.add(index).read() == base_byte {
            shadow.add(index).write(host_byte);
            base.add(index).write(host_byte);
        }
    }
}

pub(super) fn diff_ranges_host_to_guest(active: &mut ActiveMapping, local_ranges: &[(usize, usize)]) {
    let size = active.size;
    if size == 0 || active.host_pointer == 0 || active.baseline.len() != size || local_ranges.is_empty() {
        return;
    }
    // Writing through `shadow_pointer()` uses the private read-write `host_alias` when a
    // `WriteWatch` is attached, so clean guest pages stay `PROT_READ` without `mprotect` races.
    let shadow_base = active.shadow_pointer();
    let host_base = active.host_pointer as *const u8;
    let base_pointer = active.baseline.as_mut_ptr();
    for &(start, length) in local_ranges {
        if length == 0 || start >= size {
            continue;
        }
        let span = length.min(size - start);
        unsafe {
            diff_slice_host_to_guest(
                host_base.add(start),
                shadow_base.add(start),
                base_pointer.add(start),
                span,
            );
        }
    }
}

pub(super) fn intersect_range(active: &ActiveMapping, range_offset: u64, range_size: u64) -> Option<(usize, usize)> {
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

pub(super) fn physical_info_for_device(device: usize) -> PhysicalInfo {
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
    let mut buffer = [0u64; SIZE64_VK_PHYSICAL_DEVICE_MEMORY_PROPERTIES.div_ceil(8)];
    let function: unsafe extern "C" fn(usize, *mut c_void) = unsafe { std::mem::transmute(raw) };
    unsafe { function(physical, buffer.as_mut_ptr().cast()) };
    let words = unsafe {
        std::slice::from_raw_parts(
            buffer.as_ptr().cast::<u32>(),
            SIZE64_VK_PHYSICAL_DEVICE_MEMORY_PROPERTIES / 4,
        )
    };
    let count = words[0].min(32);
    let mut mask = 0u32;
    for index in 0..count {
        let flags = words[1 + index as usize * 2];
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

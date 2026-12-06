//! Page-tracked 32-bit virtual-memory arena backed by real host `mmap` and `mprotect`.
//!
//! Used by `crate::engine::memory`, `crate::translator::invalidation`,
//! `crate::android::system_calls::libc_calls::linking_memory_map`,
//! `crate::android::system_calls::threads::linux_calls`, and `crate::android::system_calls::vulkan`.
//! Uses `libc` and `crate::engine::memory::{GuestMem, MMAP_BASE, MMAP_END, PAGE}`.
//!
//! All guest `mmap`, `MAP_FIXED`, `MAP_SHARED`, partial `munmap`, `mprotect`, `mremap`, and
//! `madvise` operations inside `[MMAP_BASE, MMAP_END)` execute directly against the 4 GiB guest
//! host reservation via `MAP_FIXED`, preserving the reservation invariant by replacing unmapped
//! ranges with `PROT_NONE` anonymous `MAP_NORESERVE` mappings rather than calling host `munmap`.
//!
//! Main parts, in order: submodules, mapping flags/types, `VirtualMemoryArena` core operations,
//! global arena wrappers, and protection/granularity helpers.

#[path = "virtual_memory_remap.rs"]
mod remap;
#[cfg(test)]
#[path = "virtual_memory_tests.rs"]
mod tests;

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::engine::memory::{GuestMem, MMAP_BASE, MMAP_END, PAGE};

pub const MAP_FIXED_NOREPLACE: u32 = 0x10_0000;
pub const MREMAP_MAYMOVE: u32 = 1;
pub const MREMAP_FIXED: u32 = 2;

pub(crate) const PROT_READ_BIT: u32 = libc::PROT_READ as u32;
pub(crate) const PROT_WRITE_BIT: u32 = libc::PROT_WRITE as u32;
pub(crate) const PROT_EXEC_BIT: u32 = libc::PROT_EXEC as u32;
pub(crate) const PROT_ALLOWED_MASK: u32 = PROT_READ_BIT | PROT_WRITE_BIT | PROT_EXEC_BIT;

const MAP_SHARED_TYPE: u32 = 1;
const MAP_PRIVATE_TYPE: u32 = 2;
const MAP_SHARED_VALIDATE_TYPE: u32 = 3;

const SUPPORTED_MMAP_FLAGS: u32 = 0x3
    | libc::MAP_FIXED as u32
    | MAP_FIXED_NOREPLACE
    | libc::MAP_ANONYMOUS as u32
    | libc::MAP_NORESERVE as u32
    | libc::MAP_POPULATE as u32
    | libc::MAP_NONBLOCK as u32
    | libc::MAP_STACK as u32
    | libc::MAP_DENYWRITE as u32
    | libc::MAP_LOCKED as u32;

/// One contiguous page-aligned mapping owned inside the guest virtual-memory arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub length: u32,
    pub protection: u32,
    pub max_protection: u32,
    pub flags: u32,
    pub file_backed: bool,
    pub internal: bool,
}

/// Page-aligned bridge-owned arena mapping paired with a private host read-write alias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InternalAliasedRegion {
    pub guest_base: u32,
    pub size: u32,
    pub host_alias: usize,
}

/// Outcome of a mapping change, reporting whether translated guest code in the range may be stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapOutcome {
    pub address: u32,
    pub invalidate_code: bool,
}

/// Page-tracked virtual-memory allocator inside a subrange of the 4 GiB guest reservation.
pub struct VirtualMemoryArena {
    start: u32,
    end: u32,
    granularity: u32,
    next_hint: u32,
    mappings: BTreeMap<u32, Mapping>,
}

impl VirtualMemoryArena {
    pub fn new(start: u32, end: u32) -> Self {
        Self::with_granularity(start, end, host_page_size())
    }

    pub fn with_granularity(start: u32, end: u32, granularity: u32) -> Self {
        assert!(
            granularity >= PAGE
                && granularity.is_power_of_two()
                && start.is_multiple_of(granularity)
                && end.is_multiple_of(granularity)
                && start < end
        );
        Self {
            start,
            end,
            granularity,
            next_hint: start,
            mappings: BTreeMap::new(),
        }
    }

    /// Maps `[address, address + size)` onto real host pages inside the 4 GiB guest reservation.
    #[allow(clippy::too_many_arguments)]
    pub fn map_region(
        &mut self,
        memory: GuestMem,
        address: u32,
        length: u32,
        protection: u32,
        max_protection: u32,
        flags: u32,
        descriptor: i32,
        offset: u64,
    ) -> Result<MapOutcome, i32> {
        let size = round_up(length, self.granularity).ok_or(libc::EINVAL)?;
        if (protection & !PROT_ALLOWED_MASK) != 0 {
            return Err(libc::EINVAL);
        }
        let map_type = flags & 0x3;
        if map_type == MAP_SHARED_VALIDATE_TYPE && (flags & !SUPPORTED_MMAP_FLAGS) != 0 {
            return Err(libc::EOPNOTSUPP);
        }
        let host_share = match map_type {
            MAP_SHARED_TYPE | MAP_SHARED_VALIDATE_TYPE => libc::MAP_SHARED,
            MAP_PRIVATE_TYPE => libc::MAP_PRIVATE,
            _ => return Err(libc::EINVAL),
        };
        let anonymous = (flags & libc::MAP_ANONYMOUS as u32) != 0;
        let (host_descriptor, host_offset) = if anonymous {
            (-1, 0)
        } else {
            if !offset.is_multiple_of(u64::from(self.granularity)) || offset > i64::MAX as u64 {
                return Err(libc::EINVAL);
            }
            (descriptor, offset as libc::off_t)
        };
        if (protection & !max_protection) != 0 {
            return Err(libc::EACCES);
        }

        let fixed_replace = (flags & libc::MAP_FIXED as u32) != 0;
        let fixed_noreplace = (flags & MAP_FIXED_NOREPLACE) != 0;
        let chosen = if fixed_replace || fixed_noreplace {
            if !address.is_multiple_of(self.granularity) {
                return Err(libc::EINVAL);
            }
            let Some(end) = address.checked_add(size) else {
                return Err(libc::ENOMEM);
            };
            if address < self.start || end > self.end {
                return Err(libc::ENOMEM);
            }
            if fixed_noreplace && self.overlaps_any(address, end) {
                return Err(libc::EEXIST);
            }
            if self.has_internal_overlap(address, end) {
                return Err(libc::ENOMEM);
            }
            address
        } else {
            self.choose_free_range(address, size).ok_or(libc::ENOMEM)?
        };

        let mut host_flags = libc::MAP_FIXED | host_share;
        if anonymous {
            host_flags |= libc::MAP_ANONYMOUS;
        }
        if (flags & libc::MAP_NORESERVE as u32) != 0 || (anonymous && protection == 0) {
            host_flags |= libc::MAP_NORESERVE;
        }

        let mapped = unsafe {
            libc::mmap(
                memory.host(chosen).cast(),
                size as usize,
                host_protection(protection),
                host_flags,
                host_descriptor,
                host_offset,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Err(last_errno());
        }

        let end = chosen + size;
        let had_executable = if fixed_replace {
            self.remove_or_split_range(chosen, end)
        } else {
            false
        };
        let effective_max = max_protection & PROT_ALLOWED_MASK;
        self.mappings.insert(
            chosen,
            Mapping {
                length: size,
                protection,
                max_protection: effective_max,
                flags,
                file_backed: !anonymous,
                internal: false,
            },
        );
        if !fixed_replace && !fixed_noreplace {
            self.next_hint = if end >= self.end { self.start } else { end };
        }
        Ok(MapOutcome {
            address: chosen,
            invalidate_code: had_executable || (protection & PROT_EXEC_BIT) != 0,
        })
    }

    /// Unmaps `[address, address + size)` by atomically restoring `PROT_NONE` anonymous reservation pages.
    pub fn unmap_region(&mut self, memory: GuestMem, address: u32, length: u32) -> Result<bool, i32> {
        if !address.is_multiple_of(self.granularity) {
            return Err(libc::EINVAL);
        }
        let size = round_up(length, self.granularity).ok_or(libc::EINVAL)?;
        let end = address.checked_add(size).ok_or(libc::EINVAL)?;
        let sub_start = address.max(self.start);
        let sub_end = end.min(self.end);
        if sub_start >= sub_end || !self.overlaps_any(sub_start, sub_end) {
            return Ok(false);
        }
        if self.has_internal_overlap(sub_start, sub_end) {
            return Err(libc::ENOMEM);
        }
        reserve_guard_pages(memory, sub_start, sub_end - sub_start)?;
        Ok(self.remove_or_split_range(sub_start, sub_end))
    }

    pub(super) fn unmap_internal(&mut self, memory: GuestMem, address: u32, length: u32) -> Result<bool, i32> {
        if !address.is_multiple_of(self.granularity) {
            return Err(libc::EINVAL);
        }
        let size = round_up(length, self.granularity).ok_or(libc::EINVAL)?;
        let end = address.checked_add(size).ok_or(libc::EINVAL)?;
        let sub_start = address.max(self.start);
        let sub_end = end.min(self.end);
        if sub_start >= sub_end || !self.overlaps_any(sub_start, sub_end) {
            return Ok(false);
        }
        reserve_guard_pages(memory, sub_start, sub_end - sub_start)?;
        Ok(self.remove_or_split_range(sub_start, sub_end))
    }

    /// Returns the contiguous end of mapped readable pages starting at `address`.
    pub fn readable_end(&self, address: u32) -> Option<u32> {
        self.access_end(address, PROT_READ_BIT | PROT_WRITE_BIT | PROT_EXEC_BIT)
    }

    /// Returns the contiguous end of mapped writable pages starting at `address`.
    pub fn writable_end(&self, address: u32) -> Option<u32> {
        self.access_end(address, PROT_WRITE_BIT)
    }

    /// Whether `address` lies inside a mapping with guest `PROT_EXEC` permission.
    pub fn is_executable(&self, address: u32) -> bool {
        self.mappings
            .range(..=address)
            .next_back()
            .is_some_and(|(&start, &entry)| {
                address < start.saturating_add(entry.length) && (entry.protection & PROT_EXEC_BIT) != 0
            })
    }

    /// Whether any mapping overlapping `[start, end)` currently has guest `PROT_EXEC`.
    pub fn has_executable_overlap(&self, start: u32, end: u32) -> bool {
        self.collect_overlapping(start, end)
            .into_iter()
            .any(|(_, entry)| (entry.protection & PROT_EXEC_BIT) != 0)
    }

    pub(super) fn has_internal_overlap(&self, start: u32, end: u32) -> bool {
        self.collect_overlapping(start, end)
            .into_iter()
            .any(|(_, entry)| entry.internal)
    }

    /// Whether every byte in `[start, end)` is mapped with non-`PROT_NONE` access.
    pub fn is_accessible(&self, start: u32, end: u64) -> bool {
        let mut cursor = u64::from(start);
        while cursor < end {
            match self.readable_end(cursor as u32) {
                Some(next) => cursor = u64::from(next),
                None => return false,
            }
        }
        true
    }

    fn access_end(&self, address: u32, required_any_mask: u32) -> Option<u32> {
        let (&first_start, &first_entry) = self.mappings.range(..=address).next_back()?;
        let mut reached = first_start.checked_add(first_entry.length)?;
        if address >= reached || (first_entry.protection & required_any_mask) == 0 {
            return None;
        }
        for (&next_start, &next_entry) in self.mappings.range(reached..) {
            if next_start != reached || (next_entry.protection & required_any_mask) == 0 {
                break;
            }
            reached = next_start.saturating_add(next_entry.length);
        }
        Some(reached)
    }

    fn covers_range(&self, start: u32, end: u32) -> bool {
        let mut cursor = start;
        while cursor < end {
            let Some((&entry_start, &entry)) = self.mappings.range(..=cursor).next_back() else {
                return false;
            };
            let entry_end = entry_start.saturating_add(entry.length);
            if cursor >= entry_end {
                return false;
            }
            cursor = entry_end;
        }
        true
    }

    fn overlaps_any(&self, start: u32, end: u32) -> bool {
        if let Some((&previous_start, &previous)) = self.mappings.range(..start).next_back() {
            if previous_start.saturating_add(previous.length) > start {
                return true;
            }
        }
        self.mappings.range(start..end).next().is_some()
    }

    fn collect_overlapping(&self, start: u32, end: u32) -> Vec<(u32, Mapping)> {
        let mut result = Vec::new();
        if let Some((&previous_start, &previous)) = self.mappings.range(..start).next_back() {
            if previous_start.saturating_add(previous.length) > start {
                result.push((previous_start, previous));
            }
        }
        for (&entry_start, &entry) in self.mappings.range(start..end) {
            result.push((entry_start, entry));
        }
        result
    }

    fn remove_or_split_range(&mut self, start: u32, end: u32) -> bool {
        let overlapping = self.collect_overlapping(start, end);
        let mut had_executable = false;
        for (entry_start, entry) in overlapping {
            let entry_end = entry_start + entry.length;
            if (entry.protection & PROT_EXEC_BIT) != 0 {
                had_executable = true;
            }
            self.mappings.remove(&entry_start);
            if entry_start < start {
                self.mappings.insert(
                    entry_start,
                    Mapping {
                        length: start - entry_start,
                        ..entry
                    },
                );
            }
            if entry_end > end {
                self.mappings.insert(
                    end,
                    Mapping {
                        length: entry_end - end,
                        ..entry
                    },
                );
            }
        }
        had_executable
    }

    fn choose_free_range(&self, hint: u32, size: u32) -> Option<u32> {
        let aligned_hint = hint & !(self.granularity - 1);
        if aligned_hint >= self.start
            && aligned_hint.checked_add(size).is_some_and(|end| end <= self.end)
            && !self.overlaps_any(aligned_hint, aligned_hint + size)
        {
            return Some(aligned_hint);
        }
        self.find_aligned_free_range(size, self.granularity)
    }

    fn find_aligned_free_range(&self, size: u32, align: u32) -> Option<u32> {
        self.scan_free_range(self.next_hint, self.end, size, align)
            .or_else(|| self.scan_free_range(self.start, self.end, size, align))
    }

    fn scan_free_range(&self, low: u32, high: u32, size: u32, align: u32) -> Option<u32> {
        let mut candidate = align_up(low, align)?;
        if let Some((&previous_start, &previous)) = self.mappings.range(..candidate).next_back() {
            let previous_end = previous_start.saturating_add(previous.length);
            if previous_end > candidate {
                candidate = align_up(previous_end, align)?;
            }
        }
        for (&entry_start, &entry) in self.mappings.range(candidate..high) {
            if candidate.checked_add(size).is_some_and(|end| end <= entry_start) {
                return Some(candidate);
            }
            let entry_end = entry_start.saturating_add(entry.length);
            if entry_end > candidate {
                candidate = align_up(entry_end, align)?;
            }
        }
        if candidate.checked_add(size).is_some_and(|end| end <= high) {
            Some(candidate)
        } else {
            None
        }
    }
}

fn global_arena() -> &'static Mutex<VirtualMemoryArena> {
    static ARENA: OnceLock<Mutex<VirtualMemoryArena>> = OnceLock::new();
    ARENA.get_or_init(|| Mutex::new(VirtualMemoryArena::new(MMAP_BASE, MMAP_END)))
}

/// Host kernel page size (4 KiB or 16 KiB on modern Android devices), always a power of two >= 4 KiB.
pub fn host_page_size() -> u32 {
    static PAGE_SIZE: OnceLock<u32> = OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        let raw = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        let parsed = u32::try_from(raw).unwrap_or(PAGE);
        if parsed >= PAGE && parsed.is_power_of_two() {
            parsed
        } else {
            PAGE
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub fn map_region(
    memory: GuestMem,
    address: u32,
    length: u32,
    protection: u32,
    max_protection: u32,
    flags: u32,
    descriptor: i32,
    offset: u64,
) -> Result<MapOutcome, i32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .map_region(
            memory,
            address,
            length,
            protection,
            max_protection,
            flags,
            descriptor,
            offset,
        )
}

pub fn unmap_region(memory: GuestMem, address: u32, length: u32) -> Result<bool, i32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .unmap_region(memory, address, length)
}

pub fn protect_region(memory: GuestMem, address: u32, length: u32, protection: u32) -> Result<bool, i32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .protect_region(memory, address, length, protection)
}

pub fn remap_region(
    memory: GuestMem,
    old_address: u32,
    old_length: u32,
    new_length: u32,
    flags: u32,
    new_address: u32,
) -> Result<MapOutcome, i32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remap_region(memory, old_address, old_length, new_length, flags, new_address)
}

pub fn advise_region(memory: GuestMem, address: u32, length: u32, advice: i32) -> Result<bool, i32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .advise_region(memory, address, length, advice)
}

pub fn reserve_internal_aliased(memory: GuestMem, size: u32, alignment: u32) -> Option<InternalAliasedRegion> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .reserve_internal_aliased(memory, size, alignment)
}

pub fn release_internal_aliased(memory: GuestMem, region: InternalAliasedRegion) {
    unsafe {
        libc::munmap(region.host_alias as *mut libc::c_void, region.size as usize);
    }
    let _ = global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .unmap_internal(memory, region.guest_base, region.size);
}

pub fn readable_end(address: u32) -> Option<u32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .readable_end(address)
}

pub fn writable_end(address: u32) -> Option<u32> {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .writable_end(address)
}

pub fn is_executable(address: u32) -> bool {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .is_executable(address)
}

pub fn has_executable_overlap(start: u32, end: u32) -> bool {
    global_arena()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .has_executable_overlap(start, end)
}

/// Copies up to `max_length` readable bytes from `first` while holding the arena mutex.
pub fn copy_readable_bytes(memory: GuestMem, first: u32, max_length: u32) -> Vec<u8> {
    let arena = global_arena().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(region_end) = arena.readable_end(first) else {
        return Vec::new();
    };
    let end = region_end.min(first.saturating_add(max_length));
    memory.bytes(first, (end - first) as usize).to_vec()
}

/// Converts guest `PROT_*` flags into host protection bits (never enabling host `PROT_EXEC`).
pub fn host_protection(protection: u32) -> libc::c_int {
    if protection == 0 {
        return libc::PROT_NONE;
    }
    let mut host = 0;
    if (protection & (PROT_READ_BIT | PROT_EXEC_BIT)) != 0 {
        host |= libc::PROT_READ;
    }
    if (protection & PROT_WRITE_BIT) != 0 {
        host |= libc::PROT_READ | libc::PROT_WRITE;
    }
    host
}

pub(super) fn round_up(length: u32, granularity: u32) -> Option<u32> {
    if length == 0 {
        return None;
    }
    length
        .checked_add(granularity - 1)
        .map(|rounded| rounded & !(granularity - 1))
}

fn align_up(value: u32, align: u32) -> Option<u32> {
    value.checked_add(align - 1).map(|rounded| rounded & !(align - 1))
}

pub(super) fn reserve_guard_pages(memory: GuestMem, address: u32, size: u32) -> Result<(), i32> {
    let result = unsafe {
        libc::mmap(
            memory.host(address).cast(),
            size as usize,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    if result == libc::MAP_FAILED {
        Err(last_errno())
    } else {
        Ok(())
    }
}

pub(super) fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL)
}

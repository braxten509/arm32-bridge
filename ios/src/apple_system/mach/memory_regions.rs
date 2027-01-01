//! Mach memory regions: `vm_region_64`, `vm_region_recurse_64`, `vm_remap`, and `mach_vm_*` twins.
//!
//! Used by `super::register` and `super::memory_mapping`. Uses `crate::apple_system::near`
//! (the game's address stretch), `crate::loader::{load, symbols}`, `/proc/self/maps`, and `mremap`.
//!
//! Games map one buffer twice in a row to get a ring without a seam, so a writable remap has to
//! stay the same memory: the source is turned into shared memory and mapped at both addresses.
//!
//! Main parts, in order: Mach numbers, `Mapping`, `register`, the region and remap entry points,
//! shared helpers for `memory_mapping`, remap steps, and the `/proc/self/maps` reader.

use super::kernel::KERN_SUCCESS;
use crate::apple_system::{memory_maps, near};
use crate::loader::symbols::Registry;

extern "C" {
    fn mremap(old: *mut libc::c_void, old_size: usize, new_size: usize, flags: i32, ...) -> *mut libc::c_void;
}

const MREMAP_MAY_MOVE: i32 = 1;
const MREMAP_FIXED: i32 = 2;

const KERN_INVALID_ADDRESS: i32 = 1;
const KERN_NO_SPACE: i32 = 3;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;

const APPLE_PAGE_SIZE: usize = 16384;
const VM_FLAGS_ANYWHERE: i32 = 0x1;
const VM_FLAGS_OVERWRITE: i32 = 0x4000;
/// `VM_INHERIT_SHARE`, `_COPY` and `_NONE` are 0, 1 and 2.
const VM_INHERIT_SHARE: u32 = 0;
const VM_INHERIT_COPY: u32 = 1;
const VM_INHERIT_NONE: u32 = 2;
const VM_PROTECTION_ALL: i32 = 7;
const VM_REGION_BASIC_INFO_64: i32 = 9;
const VM_REGION_BASIC_INFO: i32 = 10;
/// `struct vm_region_basic_info_64` in 32-bit words.
const VM_REGION_BASIC_INFO_COUNT_64: u32 = 9;
/// `struct vm_region_submap_short_info_64` in 32-bit words.
const VM_REGION_SUBMAP_SHORT_INFO_COUNT_64: u32 = 12;
/// Older `struct vm_region_submap_info_64` (without `pages_reusable` / `object_id_full`).
const VM_REGION_SUBMAP_INFO_OLD_COUNT_64: u32 = 16;
/// The same struct with `pages_reusable`.
const VM_REGION_SUBMAP_INFO_MIDDLE_COUNT_64: u32 = 17;
/// Current `struct vm_region_submap_info_64` in 32-bit words.
const VM_REGION_SUBMAP_INFO_COUNT_64: u32 = 19;
const SHARE_MODE_PRIVATE: u32 = 2;
const SHARE_MODE_SHARED: u32 = 4;

/// One line of the memory map. Mach's protection bits are Linux's (read 1, write 2, run 4).
#[derive(Clone, Copy)]
pub(super) struct Mapping {
    pub start: usize,
    pub end: usize,
    pub protection: i32,
    pub shared: bool,
    pub offset: u64,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("vm_region_64", region as usize);
    registry.function("mach_vm_region", region as usize);
    registry.function("vm_region_recurse_64", region_recurse as usize);
    registry.function("mach_vm_region_recurse", region_recurse as usize);
    registry.function("vm_remap", remap as usize);
    registry.function("mach_vm_remap", remap as usize);
}

/// Returns the host kernel page size (at least 4096 bytes).
pub(super) fn host_page_size() -> usize {
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize
}

/// The region holding `address`, or the first one above it (`vm_region_recurse_64` / `mach_vm_region_recurse`).
extern "C" fn region_recurse(
    _task: u32,
    address: *mut usize,
    size: *mut usize,
    nesting_depth: *mut u32,
    info: *mut u32,
    count: *mut u32,
) -> i32 {
    if address.is_null() || size.is_null() || info.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let requested_words = unsafe { *count };
    if requested_words < VM_REGION_SUBMAP_SHORT_INFO_COUNT_64 {
        return KERN_INVALID_ARGUMENT;
    }
    let wanted = unsafe { *address };
    let found = mappings()
        .into_iter()
        .filter(|mapping| mapping.end > wanted)
        .find_map(|mapping| Some((mapping, occupied_part(&mapping, wanted)?)));
    let Some((mapping, (start, end))) = found else {
        return KERN_INVALID_ADDRESS;
    };
    let inheritance = if mapping.shared {
        VM_INHERIT_SHARE
    } else {
        VM_INHERIT_COPY
    };
    let share_mode = if mapping.shared {
        SHARE_MODE_SHARED
    } else {
        SHARE_MODE_PRIVATE
    };
    let offset = mapping.offset + (start - mapping.start) as u64;
    let packed_flags = share_mode << 24;
    let object_identifier = ((start >> 12) as u32).max(1);
    let pages_resident = ((end - start) / APPLE_PAGE_SIZE).max(1) as u32;
    let written = if requested_words >= VM_REGION_SUBMAP_INFO_OLD_COUNT_64 {
        let count_out = if requested_words >= VM_REGION_SUBMAP_INFO_COUNT_64 {
            VM_REGION_SUBMAP_INFO_COUNT_64
        } else if requested_words >= VM_REGION_SUBMAP_INFO_MIDDLE_COUNT_64 {
            VM_REGION_SUBMAP_INFO_MIDDLE_COUNT_64
        } else {
            VM_REGION_SUBMAP_INFO_OLD_COUNT_64
        };
        let words = [
            mapping.protection as u32,
            VM_PROTECTION_ALL as u32,
            inheritance,
            offset as u32,
            (offset >> 32) as u32,
            0,
            pages_resident,
            0,
            0,
            0,
            1,
            packed_flags,
            0,
            0,
            object_identifier,
            0,
            0,
            start as u32,
            (start >> 32) as u32,
        ];
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), info, count_out as usize) };
        count_out
    } else {
        let words = [
            mapping.protection as u32,
            VM_PROTECTION_ALL as u32,
            inheritance,
            offset as u32,
            (offset >> 32) as u32,
            0,
            1,
            packed_flags,
            0,
            0,
            object_identifier,
            0,
        ];
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), info, words.len()) };
        VM_REGION_SUBMAP_SHORT_INFO_COUNT_64
    };
    unsafe {
        *address = start;
        *size = end - start;
        *count = written;
        if !nesting_depth.is_null() {
            *nesting_depth = 0;
        }
    }
    KERN_SUCCESS
}

/// The region holding `address`, or the first one above it.
extern "C" fn region(
    _task: u32,
    address: *mut usize,
    size: *mut usize,
    flavor: i32,
    info: *mut u32,
    count: *mut u32,
    object_name: *mut u32,
) -> i32 {
    if flavor != VM_REGION_BASIC_INFO_64 && flavor != VM_REGION_BASIC_INFO {
        crate::log!("vm_region_64 flavor {flavor}: not known");
        return KERN_INVALID_ARGUMENT;
    }
    if address.is_null() || size.is_null() || info.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if unsafe { *count } < VM_REGION_BASIC_INFO_COUNT_64 {
        return KERN_INVALID_ARGUMENT;
    }
    let wanted = unsafe { *address };
    let found = mappings()
        .into_iter()
        .filter(|mapping| mapping.end > wanted)
        .find_map(|mapping| Some((mapping, occupied_part(&mapping, wanted)?)));
    let Some((mapping, (start, end))) = found else {
        return KERN_INVALID_ADDRESS;
    };
    let inheritance = if mapping.shared {
        VM_INHERIT_SHARE
    } else {
        VM_INHERIT_COPY
    };
    let offset = mapping.offset + (start - mapping.start) as u64;
    // protection, max_protection, inheritance, shared, reserved, offset (two words), behavior,
    // user_wired_count.
    let words = [
        mapping.protection as u32,
        VM_PROTECTION_ALL as u32,
        inheritance,
        u32::from(mapping.shared),
        0,
        offset as u32,
        (offset >> 32) as u32,
        0,
        0,
    ];
    unsafe {
        std::ptr::copy_nonoverlapping(words.as_ptr(), info, words.len());
        *address = start;
        *size = end - start;
        *count = VM_REGION_BASIC_INFO_COUNT_64;
        if !object_name.is_null() {
            *object_name = 0;
        }
    }
    KERN_SUCCESS
}

/// `vm_remap`: maps the memory at `source` again. The last three arguments come on the stack.
extern "C" fn remap(
    _target_task: u32,
    target: *mut usize,
    size: usize,
    mask: usize,
    flags: i32,
    _source_task: u32,
    source: usize,
    copy: i32,
    current_protection: *mut i32,
    maximum_protection: *mut i32,
    inheritance: u32,
) -> i32 {
    if target.is_null() || size == 0 || inheritance > VM_INHERIT_NONE {
        return KERN_INVALID_ARGUMENT;
    }
    let host_page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize;
    let start = source & !(host_page - 1);
    let Some(needed_end) = source.checked_add(size) else {
        return KERN_INVALID_ADDRESS;
    };
    let Some(length) = (needed_end - start).checked_next_multiple_of(APPLE_PAGE_SIZE) else {
        return KERN_INVALID_ARGUMENT;
    };
    let pieces = pieces_of(start, start.saturating_add(length));
    if pieces.last().is_none_or(|piece| piece.end < needed_end) {
        return KERN_INVALID_ADDRESS;
    }
    let anywhere = flags & VM_FLAGS_ANYWHERE != 0;
    let address = if anywhere {
        let Some(alignment) = mask.checked_add(1).and_then(usize::checked_next_power_of_two) else {
            return KERN_INVALID_ARGUMENT;
        };
        match near::map(length, libc::PROT_NONE, alignment.max(APPLE_PAGE_SIZE)) {
            Some(address) => address,
            None => return KERN_NO_SPACE,
        }
    } else {
        let address = unsafe { *target } & !(host_page - 1);
        if !reserve_at(address, length, flags & VM_FLAGS_OVERWRITE != 0) {
            return KERN_NO_SPACE;
        }
        address
    };
    for piece in &pieces {
        let to = address + (piece.start - start);
        let bytes = piece.end - piece.start;
        let done = if copy == 0 && piece.protection & libc::PROT_WRITE != 0 {
            share(piece, to, bytes)
        } else {
            duplicate(piece, to, bytes)
        };
        if !done {
            crate::log!("vm_remap: the system refused to map {bytes} bytes at {to:#x}");
            // Room that was free before is given back; replaced memory stays taken.
            if anywhere || flags & VM_FLAGS_OVERWRITE == 0 {
                crate::apple_system::memory_maps::ios_munmap(address, length);
            }
            return KERN_FAILURE;
        }
    }
    unsafe {
        *target = address + (source - start);
        if !current_protection.is_null() {
            *current_protection = pieces[0].protection;
        }
        if !maximum_protection.is_null() {
            *maximum_protection = VM_PROTECTION_ALL;
        }
    }
    KERN_SUCCESS
}

/// The part of `mapping` that ends above `wanted`, leaving out unused pages in the near stretch
/// and recently unmapped outside-stretch holes (both are `PROT_NONE` here, but unmapped on a phone).
fn occupied_part(mapping: &Mapping, wanted: usize) -> Option<(usize, usize)> {
    if mapping.protection != 0 || mapping.shared {
        return Some((mapping.start, mapping.end));
    }
    let next_used = if near::contains(mapping.start) {
        near::first_used_part
    } else {
        memory_maps::first_outside_used_part
    };
    let mut from = mapping.start;
    while let Some((start, end)) = next_used(from, mapping.end) {
        if end > wanted {
            return Some((start, end));
        }
        from = end;
    }
    None
}

/// The mappings covering `start..end` without a gap, cut to it (they stop at the first gap).
pub(super) fn pieces_of(start: usize, end: usize) -> Vec<Mapping> {
    let mut pieces = Vec::new();
    let mut next = start;
    for mapping in mappings() {
        if mapping.end <= next {
            continue;
        }
        if mapping.start > next || next >= end {
            break;
        }
        let piece_end = mapping.end.min(end);
        if mapping.protection == 0 && !mapping.shared {
            let used = if near::contains(mapping.start) {
                near::first_used_part(next, piece_end)
            } else {
                memory_maps::first_outside_used_part(next, piece_end)
            };
            let Some((used_start, used_end)) = used.filter(|&(used_start, _)| used_start == next) else {
                break;
            };
            let piece = Mapping {
                start: used_start,
                end: used_end,
                offset: mapping.offset + (used_start - mapping.start) as u64,
                ..mapping
            };
            next = piece.end;
            pieces.push(piece);
            if next < piece_end {
                break;
            }
            continue;
        }
        let piece = Mapping {
            start: next,
            end: piece_end,
            offset: mapping.offset + (next - mapping.start) as u64,
            ..mapping
        };
        next = piece.end;
        pieces.push(piece);
    }
    pieces
}

/// Takes a fixed target range; without `overwrite` it must be free.
pub(super) fn reserve_at(address: usize, length: usize, overwrite: bool) -> bool {
    if near::contains(address) {
        return near::claim(address, length, overwrite);
    }
    memory_maps::reserve_outside_at(address, length, overwrite)
}

/// Makes `to` the same memory as the writable piece.
fn share(piece: &Mapping, to: usize, bytes: usize) -> bool {
    let from = piece.start as *mut libc::c_void;
    let move_to = MREMAP_MAY_MOVE | MREMAP_FIXED;
    unsafe {
        if piece.shared {
            return mremap(from, 0, bytes, move_to, to as *mut libc::c_void) != libc::MAP_FAILED;
        }
        let flags = libc::MAP_SHARED | libc::MAP_ANONYMOUS;
        let fresh = libc::mmap(
            std::ptr::null_mut(),
            bytes,
            libc::PROT_READ | libc::PROT_WRITE,
            flags,
            -1,
            0,
        );
        if fresh == libc::MAP_FAILED {
            return false;
        }
        libc::mprotect(from, bytes, piece.protection | libc::PROT_READ);
        std::ptr::copy_nonoverlapping(from as *const u8, fresh as *mut u8, bytes);
        // An old size of zero maps the shared pages a second time, over the source.
        if mremap(fresh, 0, bytes, move_to, from) == libc::MAP_FAILED {
            libc::mprotect(from, bytes, piece.protection);
            libc::munmap(fresh, bytes);
            return false;
        }
        libc::mprotect(from, bytes, piece.protection);
        if mremap(fresh, bytes, bytes, move_to, to as *mut libc::c_void) == libc::MAP_FAILED {
            libc::munmap(fresh, bytes);
            return false;
        }
        libc::mprotect(to as *mut _, bytes, piece.protection) == 0
    }
}

/// Fills `to` with its own copy of the piece.
fn duplicate(piece: &Mapping, to: usize, bytes: usize) -> bool {
    let target = to as *mut libc::c_void;
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
    unsafe {
        if libc::mmap(target, bytes, libc::PROT_READ | libc::PROT_WRITE, flags, -1, 0) == libc::MAP_FAILED {
            return false;
        }
        if piece.protection == 0 {
            return libc::mprotect(target, bytes, 0) == 0;
        }
        let from = piece.start as *mut libc::c_void;
        let readable = piece.protection & libc::PROT_READ != 0;
        if !readable && libc::mprotect(from, bytes, piece.protection | libc::PROT_READ) != 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(from as *const u8, target as *mut u8, bytes);
        if !readable {
            libc::mprotect(from, bytes, piece.protection);
        }
        if libc::mprotect(target, bytes, piece.protection) != 0 {
            return false;
        }
    }
    if piece.protection & libc::PROT_EXEC != 0 {
        crate::loader::load::clear_cache(to, to + bytes);
    }
    true
}

/// Every mapping of the process, in address order.
fn mappings() -> Vec<Mapping> {
    let text = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    text.lines().filter_map(mapping_of).collect()
}

/// Reads "start-end rwxp offset ...".
fn mapping_of(line: &str) -> Option<Mapping> {
    let mut fields = line.split_whitespace();
    let (start, end) = fields.next()?.split_once('-')?;
    let permissions = fields.next()?.as_bytes();
    let offset = u64::from_str_radix(fields.next()?, 16).ok()?;
    let mut protection = 0;
    for (index, (letter, bit)) in [
        (b'r', libc::PROT_READ),
        (b'w', libc::PROT_WRITE),
        (b'x', libc::PROT_EXEC),
    ]
    .into_iter()
    .enumerate()
    {
        if permissions.get(index) == Some(&letter) {
            protection |= bit;
        }
    }
    Some(Mapping {
        start: usize::from_str_radix(start, 16).ok()?,
        end: usize::from_str_radix(end, 16).ok()?,
        protection,
        shared: permissions.get(3) == Some(&b's'),
        offset,
    })
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple_system::mach::kernel::{vm_allocate, vm_deallocate, vm_protect};

    /// A freed page inside an allocated pair stays free to `vm_region_64` and is not stolen by
    /// intervening "anywhere" mappings before fixed `vm_remap` places a template page into it.
    #[own_test]
    fn freed_hole_survives_anywhere_mappings_and_reads_free() {
        const MARKER_BYTE: u8 = 0x5A;
        const INTERVENING_COUNT: usize = 8;
        const APPLE_MAP_PRIVATE_ANONYMOUS: i32 = 0x1002;

        let mut template = 0usize;
        assert_eq!(
            vm_allocate(0, &mut template, APPLE_PAGE_SIZE, VM_FLAGS_ANYWHERE),
            KERN_SUCCESS
        );
        unsafe { *(template as *mut u8) = MARKER_BYTE };
        assert_eq!(
            vm_protect(0, template, APPLE_PAGE_SIZE, 0, libc::PROT_READ | libc::PROT_EXEC),
            KERN_SUCCESS
        );

        let mut pair = 0usize;
        assert_eq!(
            vm_allocate(0, &mut pair, 2 * APPLE_PAGE_SIZE, VM_FLAGS_ANYWHERE),
            KERN_SUCCESS
        );
        let hole = pair + APPLE_PAGE_SIZE;
        assert_eq!(vm_deallocate(0, hole, APPLE_PAGE_SIZE), KERN_SUCCESS);

        let mut query_address = hole;
        let mut query_size = 0usize;
        let mut info = [0u32; VM_REGION_BASIC_INFO_COUNT_64 as usize];
        let mut info_count = VM_REGION_BASIC_INFO_COUNT_64;
        let mut object_name = 0u32;
        let region_status = region(
            0,
            &mut query_address,
            &mut query_size,
            VM_REGION_BASIC_INFO_64,
            info.as_mut_ptr(),
            &mut info_count,
            &mut object_name,
        );
        assert!(
            region_status == KERN_INVALID_ADDRESS || query_address >= hole + APPLE_PAGE_SIZE,
            "freed hole {hole:#x} looked mapped at {query_address:#x}..+{query_size:#x}"
        );

        let mut intervening = [0usize; INTERVENING_COUNT];
        for slot in &mut intervening {
            let mut other = 0usize;
            assert_eq!(
                vm_allocate(0, &mut other, APPLE_PAGE_SIZE, VM_FLAGS_ANYWHERE),
                KERN_SUCCESS
            );
            assert!(other != hole, "anywhere vm_allocate stole the just-freed hole");
            *slot = other;
        }
        let extra_map = memory_maps::ios_mmap(
            0,
            APPLE_PAGE_SIZE,
            libc::PROT_READ | libc::PROT_WRITE,
            APPLE_MAP_PRIVATE_ANONYMOUS,
            -1,
            0,
        );
        assert!(extra_map != libc::MAP_FAILED as usize && extra_map != hole);

        let mut target = hole;
        let mut current_protection = 0;
        let mut maximum_protection = 0;
        let remap_status = remap(
            0,
            &mut target,
            APPLE_PAGE_SIZE,
            0,
            0,
            0,
            template,
            0,
            &mut current_protection,
            &mut maximum_protection,
            VM_INHERIT_COPY,
        );
        assert_eq!(remap_status, KERN_SUCCESS, "fixed vm_remap into freed hole failed");
        assert_eq!(target, hole);
        assert_eq!(unsafe { *(hole as *const u8) }, MARKER_BYTE);

        memory_maps::ios_munmap(extra_map, APPLE_PAGE_SIZE);
        for other in intervening {
            vm_deallocate(0, other, APPLE_PAGE_SIZE);
        }
        vm_deallocate(0, pair, 2 * APPLE_PAGE_SIZE);
        vm_deallocate(0, template, APPLE_PAGE_SIZE);
    }
}

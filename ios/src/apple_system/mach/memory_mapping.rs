//! Extended Mach virtual memory calls: `mach_vm_*`, `vm_write`, `vm_copy`, `vm_map`, and memory entries.
//!
//! Used by `super::register` and `super::kernel` (`vm_read_overwrite`). Uses `super::{kernel,
//! memory_regions, ports}`, `crate::apple_system::{memory_maps, near}`, `crate::loader::{load, symbols}`,
//! and Linux `memfd_create` / `mmap` / `process_vm_readv` / `process_vm_writev`.
//!
//! `mach_make_memory_entry_64` creates a shared backing descriptor (via `memfd_create` or an
//! unlinked temporary file) stored under a real Mach port handle, and `vm_map` / `mach_vm_map`
//! map either that memory entry or fresh anonymous pages at any aligned or fixed address.
//!
//! Main parts, in order: Mach VM constants, `register`, safe read/write/copy calls, memory entry
//! creation, `vm_map`/`mach_vm_map`, and private backing-file and alignment helpers.

use super::kernel::{vm_allocate, vm_deallocate, vm_protect, APPLE_PAGE_SIZE, KERN_SUCCESS};
use super::memory_regions::{host_page_size, pieces_of, reserve_at};
use super::ports::{self, MemoryEntry, MACH_PORT_NULL};
use crate::apple_system::{memory_maps, near};
use crate::loader::symbols::Registry;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const KERN_INVALID_ADDRESS: i32 = 1;
const KERN_PROTECTION_FAILURE: i32 = 2;
const KERN_NO_SPACE: i32 = 3;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_FAILURE: i32 = 5;

const VM_FLAGS_ANYWHERE: i32 = 0x1;
const VM_FLAGS_OVERWRITE: i32 = 0x4000;
const VM_INHERIT_NONE: u32 = 2;
const VM_PROTECTION_MASK: i32 = 7;
const MAP_MEM_NAMED_CREATE: i32 = 0x02_0000;
/// The entry is a snapshot: later writes to the source stay private to it.
const MAP_MEM_VM_COPY: i32 = 0x20_0000;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

/// Registers extended `mach_vm_*`, `vm_write`, `vm_copy`, `vm_map`, and memory entry symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_vm_allocate", vm_allocate as usize);
    registry.function("mach_vm_deallocate", vm_deallocate as usize);
    registry.function("mach_vm_protect", vm_protect as usize);
    registry.function("mach_vm_read_overwrite", safe_read_overwrite as usize);
    registry.function("vm_write", vm_write as usize);
    registry.function("mach_vm_write", vm_write as usize);
    registry.function("vm_copy", vm_copy as usize);
    registry.function("mach_vm_copy", vm_copy as usize);
    registry.function("mach_make_memory_entry_64", mach_make_memory_entry_64 as usize);
    registry.function("vm_map", vm_map as usize);
    registry.function("mach_vm_map", vm_map as usize);
}

/// Safely reads `size` bytes from `address` into `data` without crashing on unmapped pages.
pub(super) extern "C" fn safe_read_overwrite(
    _task: u32,
    address: usize,
    size: usize,
    data: usize,
    out_size: *mut usize,
) -> i32 {
    if out_size.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    if size == 0 {
        unsafe { *out_size = 0 };
        return KERN_SUCCESS;
    }
    if address == 0 || data == 0 {
        return KERN_INVALID_ADDRESS;
    }
    let local = libc::iovec {
        iov_base: data as *mut libc::c_void,
        iov_len: size,
    };
    let remote = libc::iovec {
        iov_base: address as *mut libc::c_void,
        iov_len: size,
    };
    let copied = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
    if copied == size as isize {
        unsafe { *out_size = size };
        return KERN_SUCCESS;
    }
    let error = std::io::Error::last_os_error().raw_os_error();
    if error == Some(libc::EFAULT) {
        return KERN_INVALID_ADDRESS;
    }
    let Some(end) = address.checked_add(size) else {
        return KERN_INVALID_ADDRESS;
    };
    let pieces = pieces_of(address, end);
    if pieces.last().is_none_or(|piece| piece.end < end)
        || pieces.iter().any(|piece| piece.protection & libc::PROT_READ == 0)
    {
        return KERN_INVALID_ADDRESS;
    }
    unsafe {
        std::ptr::copy(address as *const u8, data as *mut u8, size);
        *out_size = size;
    }
    KERN_SUCCESS
}

extern "C" fn vm_write(_task: u32, address: usize, data: usize, data_count: u32) -> i32 {
    let size = data_count as usize;
    if size == 0 {
        return KERN_SUCCESS;
    }
    if address == 0 || data == 0 {
        return KERN_INVALID_ADDRESS;
    }
    let Some(end) = address.checked_add(size) else {
        return KERN_INVALID_ADDRESS;
    };
    let pieces = pieces_of(address, end);
    if pieces.last().is_none_or(|piece| piece.end < end) {
        return KERN_INVALID_ADDRESS;
    }
    if pieces.iter().any(|piece| piece.protection & libc::PROT_WRITE == 0) {
        return KERN_PROTECTION_FAILURE;
    }
    let local = libc::iovec {
        iov_base: data as *mut libc::c_void,
        iov_len: size,
    };
    let remote = libc::iovec {
        iov_base: address as *mut libc::c_void,
        iov_len: size,
    };
    let written = unsafe { libc::process_vm_writev(libc::getpid(), &local, 1, &remote, 1, 0) };
    if written != size as isize {
        let error = std::io::Error::last_os_error().raw_os_error();
        if error == Some(libc::EFAULT) {
            return KERN_INVALID_ADDRESS;
        }
        unsafe { std::ptr::copy(data as *const u8, address as *mut u8, size) };
    }
    if pieces.iter().any(|piece| piece.protection & libc::PROT_EXEC != 0) {
        crate::loader::load::clear_cache(address, end);
    }
    KERN_SUCCESS
}

extern "C" fn vm_copy(_task: u32, source_address: usize, size: usize, destination_address: usize) -> i32 {
    if size == 0 {
        return KERN_SUCCESS;
    }
    if source_address == 0 || destination_address == 0 {
        return KERN_INVALID_ADDRESS;
    }
    let (Some(source_end), Some(destination_end)) =
        (source_address.checked_add(size), destination_address.checked_add(size))
    else {
        return KERN_INVALID_ADDRESS;
    };
    let source_pieces = pieces_of(source_address, source_end);
    if source_pieces.last().is_none_or(|piece| piece.end < source_end)
        || source_pieces
            .iter()
            .any(|piece| piece.protection & libc::PROT_READ == 0)
    {
        return KERN_INVALID_ADDRESS;
    }
    let destination_pieces = pieces_of(destination_address, destination_end);
    if destination_pieces
        .last()
        .is_none_or(|piece| piece.end < destination_end)
    {
        return KERN_INVALID_ADDRESS;
    }
    if destination_pieces
        .iter()
        .any(|piece| piece.protection & libc::PROT_WRITE == 0)
    {
        return KERN_PROTECTION_FAILURE;
    }
    unsafe { std::ptr::copy(source_address as *const u8, destination_address as *mut u8, size) };
    if destination_pieces
        .iter()
        .any(|piece| piece.protection & libc::PROT_EXEC != 0)
    {
        crate::loader::load::clear_cache(destination_address, destination_end);
    }
    KERN_SUCCESS
}

/// Creates a shared memory entry port backed by an anonymous descriptor.
extern "C" fn mach_make_memory_entry_64(
    _target_task: u32,
    size_inout: *mut u64,
    offset: u64,
    permission: i32,
    object_handle_out: *mut u32,
    _parent_entry: u32,
) -> i32 {
    if size_inout.is_null() || object_handle_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let host_page = host_page_size();
    let requested = unsafe { *size_inout as usize };
    if requested == 0 {
        return KERN_INVALID_ARGUMENT;
    }
    // Without `MAP_MEM_NAMED_CREATE`, `offset` is the address of memory to wrap.
    let wraps = permission & MAP_MEM_NAMED_CREATE == 0 && offset != 0;
    let source = (offset as usize) & !(host_page - 1);
    let skew = if wraps { offset as usize - source } else { 0 };
    let Some(size) = requested
        .checked_add(skew)
        .and_then(|bytes| bytes.checked_next_multiple_of(host_page))
        .filter(|&bytes| bytes <= isize::MAX as usize / 2)
    else {
        return KERN_INVALID_ARGUMENT;
    };
    // `vm_map` rounds lengths to Apple's 16 KiB page, so the file has that much room to spare.
    let Some(descriptor) = create_backing_descriptor(size.next_multiple_of(APPLE_PAGE_SIZE) + APPLE_PAGE_SIZE) else {
        return KERN_FAILURE;
    };
    if wraps {
        let Some(source_end) = source.checked_add(size) else {
            return KERN_INVALID_ADDRESS;
        };
        let pieces = pieces_of(source, source_end);
        if pieces.last().is_none_or(|piece| piece.end < source_end) {
            return KERN_INVALID_ADDRESS;
        }
        if !populate_and_share_source(&descriptor, source, size, &pieces, permission) {
            return KERN_FAILURE;
        }
    }
    let entry = Arc::new(MemoryEntry {
        descriptor,
        size,
        maximum_protection: (permission & VM_PROTECTION_MASK) | libc::PROT_READ,
    });
    let handle = ports::register_memory_entry(entry);
    unsafe {
        *size_inout = size as u64;
        *object_handle_out = handle;
    }
    KERN_SUCCESS
}

/// Maps either anonymous memory (`object == 0`) or a `mach_make_memory_entry_64` handle.
#[allow(clippy::too_many_arguments)]
extern "C" fn vm_map(
    _target_task: u32,
    address_inout: *mut usize,
    size: usize,
    mask: usize,
    flags: i32,
    object: u32,
    offset: u64,
    copy: i32,
    // Apple packs the two 4-byte protections (current, then maximum) into one 8-byte stack slot.
    protections: u64,
    inheritance: u32,
) -> i32 {
    let current_protection = protections as u32 as i32;
    if address_inout.is_null() || size == 0 || inheritance > VM_INHERIT_NONE {
        return KERN_INVALID_ARGUMENT;
    }
    let host_page = host_page_size();
    let anywhere = flags & VM_FLAGS_ANYWHERE != 0;
    let overwrite = flags & VM_FLAGS_OVERWRITE != 0;
    let round_unit = if anywhere { APPLE_PAGE_SIZE } else { host_page };
    let Some(length) = size.checked_next_multiple_of(round_unit) else {
        return KERN_INVALID_ARGUMENT;
    };
    let entry = if object == MACH_PORT_NULL {
        None
    } else {
        let Some(found) = ports::memory_entry(object) else {
            return KERN_INVALID_ARGUMENT;
        };
        let start = offset as usize;
        let room = found.size.next_multiple_of(APPLE_PAGE_SIZE);
        if !start.is_multiple_of(host_page) || start >= found.size || size > room - start {
            return KERN_INVALID_ARGUMENT;
        }
        Some(found)
    };
    let address = if anywhere {
        let Some(alignment) = mask
            .checked_add(1)
            .and_then(usize::checked_next_power_of_two)
            .map(|value| value.max(APPLE_PAGE_SIZE))
        else {
            return KERN_INVALID_ARGUMENT;
        };
        match allocate_aligned_range(length, alignment) {
            Some(address) => address,
            None => return KERN_NO_SPACE,
        }
    } else {
        let target = unsafe { *address_inout } & !(host_page - 1);
        if !reserve_at(target, length, overwrite) {
            return KERN_NO_SPACE;
        }
        target
    };

    let protection = current_protection & VM_PROTECTION_MASK;
    if let Some(memory) = &entry {
        if copy == 0 && protection & !memory.maximum_protection != 0 {
            if anywhere || !overwrite {
                memory_maps::ios_munmap(address, length);
            }
            return KERN_PROTECTION_FAILURE;
        }
    }
    let mapped = match entry {
        None => unsafe {
            libc::mmap(
                address as *mut libc::c_void,
                length,
                protection,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
                -1,
                0,
            )
        },
        Some(memory) => {
            let sharing = if copy != 0 { libc::MAP_PRIVATE } else { libc::MAP_SHARED };
            unsafe {
                libc::mmap(
                    address as *mut libc::c_void,
                    length,
                    protection,
                    sharing | libc::MAP_FIXED,
                    memory.descriptor.as_raw_fd(),
                    offset as i64,
                )
            }
        }
    };
    if mapped == libc::MAP_FAILED {
        if anywhere || !overwrite {
            memory_maps::ios_munmap(address, length);
        }
        return KERN_FAILURE;
    }
    if protection & libc::PROT_EXEC != 0 {
        crate::loader::load::clear_cache(address, address + length);
    }
    unsafe { *address_inout = address };
    KERN_SUCCESS
}

fn allocate_aligned_range(length: usize, alignment: usize) -> Option<usize> {
    if let Some(near_address) = near::map(length, libc::PROT_NONE, alignment) {
        return Some(near_address);
    }
    let extra = alignment;
    let total = length.checked_add(extra)?;
    let mut raw = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            total,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if raw == libc::MAP_FAILED && memory_maps::drain_outside_holds() {
        raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
    }
    if raw == libc::MAP_FAILED {
        return None;
    }
    let raw_address = raw as usize;
    let aligned = (raw_address + alignment - 1) & !(alignment - 1);
    unsafe {
        if aligned > raw_address {
            libc::munmap(raw_address as *mut libc::c_void, aligned - raw_address);
        }
        let tail = raw_address + total - (aligned + length);
        if tail > 0 {
            libc::munmap((aligned + length) as *mut libc::c_void, tail);
        }
    }
    Some(aligned)
}

fn create_backing_descriptor(size: usize) -> Option<OwnedFd> {
    let raw = unsafe { libc::syscall(libc::SYS_memfd_create, c"mach_memory_entry".as_ptr(), libc::MFD_CLOEXEC) as i32 };
    let descriptor = if raw >= 0 {
        unsafe { OwnedFd::from_raw_fd(raw) }
    } else {
        create_unlinked_temp_file()?
    };
    if unsafe { libc::ftruncate(descriptor.as_raw_fd(), size as i64) } != 0 {
        return None;
    }
    Some(descriptor)
}

fn create_unlinked_temp_file() -> Option<OwnedFd> {
    let directory = std::env::temp_dir();
    let process = unsafe { libc::getpid() };
    let sequence = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("gamebridge-mach-mem-{process}-{sequence}"));
    let text = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    let raw = unsafe { libc::open(text.as_ptr(), flags, 0o600) };
    if raw < 0 {
        return None;
    }
    unsafe { libc::unlink(text.as_ptr()) };
    Some(unsafe { OwnedFd::from_raw_fd(raw) })
}

fn populate_and_share_source(
    descriptor: &OwnedFd,
    source: usize,
    size: usize,
    pieces: &[super::memory_regions::Mapping],
    permission: i32,
) -> bool {
    let staging = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            descriptor.as_raw_fd(),
            0,
        )
    };
    if staging == libc::MAP_FAILED {
        return false;
    }
    for piece in pieces {
        let offset = piece.start - source;
        let bytes = piece.end - piece.start;
        let readable = piece.protection & libc::PROT_READ != 0;
        unsafe {
            if !readable
                && libc::mprotect(
                    piece.start as *mut libc::c_void,
                    bytes,
                    piece.protection | libc::PROT_READ,
                ) != 0
            {
                libc::munmap(staging, size);
                return false;
            }
            std::ptr::copy_nonoverlapping(piece.start as *const u8, (staging as *mut u8).add(offset), bytes);
            if !readable {
                libc::mprotect(piece.start as *mut libc::c_void, bytes, piece.protection);
            }
        }
    }
    unsafe { libc::munmap(staging, size) };
    let writable =
        permission & libc::PROT_WRITE != 0 || pieces.iter().any(|piece| piece.protection & libc::PROT_WRITE != 0);
    let should_share = permission & MAP_MEM_VM_COPY == 0 && writable;
    if should_share {
        for piece in pieces {
            let offset = piece.start - source;
            let bytes = piece.end - piece.start;
            let remapped = unsafe {
                libc::mmap(
                    piece.start as *mut libc::c_void,
                    bytes,
                    piece.protection,
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    descriptor.as_raw_fd(),
                    offset as i64,
                )
            };
            if remapped == libc::MAP_FAILED {
                return false;
            }
            if piece.protection & libc::PROT_EXEC != 0 {
                crate::loader::load::clear_cache(piece.start, piece.end);
            }
        }
    }
    true
}

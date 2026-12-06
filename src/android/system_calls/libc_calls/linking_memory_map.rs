//! Memory-map handlers and dynamic-linking dispatch for 32-bit Android guest code.
//!
//! Used by `super::handler` and `crate::android::system_calls::threads::linux_calls`. Delegates
//! `dl*`, TLS, and unwind symbols to `dynamic_linking`, and routes `mmap*`, `mremap`, `munmap`,
//! `mprotect`, and `madvise` through `crate::engine::virtual_memory` and `super::ashmem`.
//!
//! Main parts, in order: `dynamic_linking` submodule, `handler` dispatch, status helpers, and
//! shared `map_guest_memory` / `unmap_guest_memory` / `remap_guest_memory` / `protect_guest_memory`
//! / `advise_guest_memory` entry points.

#[path = "dynamic_linking.rs"]
mod dynamic_linking;

use super::set_errno;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::engine::{log, memory, virtual_memory};
use crate::handler;
use crate::translator;

pub(super) fn handler(name: &str) -> Option<Handler> {
    if let Some(found) = dynamic_linking::handler(name) {
        return Some(found);
    }
    match name {
        // ---- memory mapping ----
        // Guest mappings run directly against `[MMAP_BASE, MMAP_END)` inside the 4 GiB
        // reservation via real host `mmap(..., MAP_FIXED, ...)` and `mprotect`.
        "mmap" => handler!(|uc, args| {
            let (address, length, protection, flags, descriptor, offset) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32(), args.i32());
            if offset < 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            finish_map(
                uc,
                map_guest_memory(uc, address, length, protection, flags, descriptor, offset as u64),
            )
        }),
        "mmap64" => handler!(|uc, args| {
            let (address, length, protection, flags, descriptor, offset) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32(), args.i64());
            if offset < 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            finish_map(
                uc,
                map_guest_memory(uc, address, length, protection, flags, descriptor, offset as u64),
            )
        }),
        "__mmap2" => handler!(|uc, args| {
            let (address, length, protection, flags, descriptor, pages) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32(), args.u32());
            finish_map(
                uc,
                map_guest_memory(
                    uc,
                    address,
                    length,
                    protection,
                    flags,
                    descriptor,
                    u64::from(pages) * u64::from(memory::PAGE),
                ),
            )
        }),
        "mremap" => handler!(|uc, args| {
            let (old, old_length, new_length, flags) = (args.u32(), args.u32(), args.u32(), args.u32());
            let new_address = if (flags & virtual_memory::MREMAP_FIXED) != 0 {
                args.u32()
            } else {
                0
            };
            finish_map(
                uc,
                remap_guest_memory(uc, old, old_length, new_length, flags, new_address),
            )
        }),
        "munmap" => handler!(|uc, args| {
            let (address, length) = (args.u32(), args.u32());
            finish_status(uc, unmap_guest_memory(uc, address, length))
        }),
        "mprotect" => handler!(|uc, args| {
            let (address, length, protection) = (args.u32(), args.u32(), args.u32());
            finish_status(uc, protect_guest_memory(uc, address, length, protection))
        }),
        "madvise" => handler!(|uc, args| {
            let (address, length, advice) = (args.u32(), args.u32(), args.i32());
            finish_status(uc, advise_guest_memory(uc, address, length, advice))
        }),
        "posix_madvise" => handler!(|uc, args| {
            let (_address, _length, advice) = (args.u32(), args.u32(), args.i32());
            if (0..=4).contains(&advice) {
                Ret::U32(0)
            } else {
                Ret::U32(libc::EINVAL as u32)
            }
        }),
        _ => None,
    }
}

fn page_round(length: u32) -> u32 {
    let page = virtual_memory::host_page_size();
    length.saturating_add(page - 1) & !(page - 1)
}

fn finish_map(uc: &Uc, result: Result<u32, i32>) -> Ret {
    match result {
        Ok(address) => Ret::U32(address),
        Err(error) => {
            set_errno(uc, error);
            Ret::U32(u32::MAX)
        }
    }
}

fn finish_status(uc: &Uc, result: Result<(), i32>) -> Ret {
    match result {
        Ok(()) => Ret::U32(0),
        Err(error) => {
            set_errno(uc, error);
            Ret::U32(u32::MAX)
        }
    }
}

/// Shared `mmap`/`mmap64`/`__mmap2`/`SYS_mmap2` implementation with ashmem and JIT eviction.
pub(in crate::android::system_calls) fn map_guest_memory(
    uc: &Uc,
    address: u32,
    length: u32,
    protection: u32,
    flags: u32,
    descriptor: i32,
    offset: u64,
) -> Result<u32, i32> {
    let anonymous = (flags & libc::MAP_ANONYMOUS as u32) != 0;
    let (max_protection, ashmem_identity) = if anonymous {
        (virtual_memory::PROT_ALLOWED_MASK, None)
    } else {
        super::ashmem::prepare_mapping(descriptor, protection, offset, length)?
    };
    if (flags & libc::MAP_FIXED as u32) != 0 && length > 0 {
        let end = address.saturating_add(page_round(length));
        if virtual_memory::has_executable_overlap(address, end) {
            runtime::note_code_change(address, end);
            translator::evict_range(uc, address, end);
        }
    }
    let outcome = virtual_memory::map_region(
        mem(),
        address,
        length,
        protection,
        max_protection,
        flags,
        descriptor,
        offset,
    )?;
    if let Some(identity) = ashmem_identity {
        super::ashmem::mark_mapped(identity);
    }
    if outcome.invalidate_code {
        let end = outcome.address.saturating_add(page_round(length));
        runtime::note_code_change(outcome.address, end);
        translator::evict_range(uc, outcome.address, end);
    }
    Ok(outcome.address)
}

/// Shared `munmap`/`SYS_munmap` implementation that evicts stale code before unmapping host pages.
pub(in crate::android::system_calls) fn unmap_guest_memory(uc: &Uc, address: u32, length: u32) -> Result<(), i32> {
    if length > 0 {
        let end = address.saturating_add(page_round(length));
        if virtual_memory::has_executable_overlap(address, end) {
            runtime::note_code_change(address, end);
            translator::evict_range(uc, address, end);
        }
    }
    let had_executable = virtual_memory::unmap_region(mem(), address, length)?;
    if had_executable {
        let end = address.saturating_add(page_round(length));
        runtime::note_code_change(address, end);
        translator::evict_range(uc, address, end);
    }
    Ok(())
}

/// Shared `mremap`/`SYS_mremap` implementation that evicts stale code before mutating pages.
pub(in crate::android::system_calls) fn remap_guest_memory(
    uc: &Uc,
    old_address: u32,
    old_length: u32,
    new_length: u32,
    flags: u32,
    new_address: u32,
) -> Result<u32, i32> {
    let old_end = old_address.saturating_add(page_round(old_length));
    if virtual_memory::has_executable_overlap(old_address, old_end) {
        runtime::note_code_change(old_address, old_end);
        translator::evict_range(uc, old_address, old_end);
    }
    if (flags & virtual_memory::MREMAP_FIXED) != 0 && new_length > 0 {
        let dest_end = new_address.saturating_add(page_round(new_length));
        if virtual_memory::has_executable_overlap(new_address, dest_end) {
            runtime::note_code_change(new_address, dest_end);
            translator::evict_range(uc, new_address, dest_end);
        }
    }
    let outcome = virtual_memory::remap_region(mem(), old_address, old_length, new_length, flags, new_address)?;
    if outcome.invalidate_code {
        runtime::note_code_change(old_address, old_end);
        translator::evict_range(uc, old_address, old_end);
        let new_end = outcome.address.saturating_add(page_round(new_length));
        runtime::note_code_change(outcome.address, new_end);
        translator::evict_range(uc, outcome.address, new_end);
    }
    Ok(outcome.address)
}

/// Shared `mprotect`/`SYS_mprotect` handling both arena subranges and library write-enabling.
pub(in crate::android::system_calls) fn protect_guest_memory(
    uc: &Uc,
    address: u32,
    length: u32,
    protection: u32,
) -> Result<(), i32> {
    if !address.is_multiple_of(memory::PAGE) || (protection & !virtual_memory::PROT_ALLOWED_MASK) != 0 {
        return Err(libc::EINVAL);
    }
    if length == 0 {
        return Ok(());
    }
    let rounded = page_round(length);
    let end = address.checked_add(rounded).ok_or(libc::ENOMEM)?;
    if protection & libc::PROT_EXEC as u32 != 0 && !memory::fixed(address) {
        log::line(&format!(
            "[bridge] game made memory executable at {address:#x} ({length} bytes): code made while running"
        ));
    }

    let arena_start = address.max(memory::MMAP_BASE);
    let arena_end = end.min(memory::MMAP_END);
    if arena_start < arena_end {
        if (address < memory::MMAP_BASE && !memory::layout().mapped(address, u64::from(memory::MMAP_BASE)))
            || (end > memory::MMAP_END && !memory::layout().mapped(memory::MMAP_END, u64::from(end)))
        {
            return Err(libc::ENOMEM);
        }
        if virtual_memory::has_executable_overlap(arena_start, arena_end) {
            runtime::note_code_change(arena_start, arena_end);
            translator::evict_range(uc, arena_start, arena_end);
        }
        let invalidated = virtual_memory::protect_region(mem(), arena_start, arena_end - arena_start, protection)?;
        if invalidated {
            runtime::note_code_change(arena_start, arena_end);
            translator::evict_range(uc, arena_start, arena_end);
        }
    }

    // Library code or constants made writable: they may change now.
    static UNFIXING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _serial_guard = UNFIXING.lock().unwrap_or_else(|poison| poison.into_inner());
    if protection & libc::PROT_WRITE as u32 != 0 && memory::unfix(address, end) {
        log::line(&format!(
            "[bridge] game made read-only library memory writable at {address:#x} ({length} bytes): watched as made code from now on"
        ));
        runtime::note_code_change(address, end);
        translator::invalidate_library(uc, address, end);
    }
    Ok(())
}

/// Shared `madvise`/`SYS_madvise` handling arena subranges and code eviction on content clear.
pub(in crate::android::system_calls) fn advise_guest_memory(
    uc: &Uc,
    address: u32,
    length: u32,
    advice: i32,
) -> Result<(), i32> {
    if !address.is_multiple_of(memory::PAGE) {
        return Err(libc::EINVAL);
    }
    if length == 0 {
        return Ok(());
    }
    let rounded = page_round(length);
    let end = address.checked_add(rounded).ok_or(libc::ENOMEM)?;
    let arena_start = address.max(memory::MMAP_BASE);
    let arena_end = end.min(memory::MMAP_END);
    if arena_start < arena_end {
        if (address < memory::MMAP_BASE && !memory::layout().mapped(address, u64::from(memory::MMAP_BASE)))
            || (end > memory::MMAP_END && !memory::layout().mapped(memory::MMAP_END, u64::from(end)))
        {
            return Err(libc::ENOMEM);
        }
        let content_changed = matches!(advice, libc::MADV_DONTNEED | libc::MADV_FREE);
        if content_changed && virtual_memory::has_executable_overlap(arena_start, arena_end) {
            runtime::note_code_change(arena_start, arena_end);
            translator::evict_range(uc, arena_start, arena_end);
        }
        let invalidated = virtual_memory::advise_region(mem(), arena_start, arena_end - arena_start, advice)?;
        if invalidated {
            runtime::note_code_change(arena_start, arena_end);
            translator::evict_range(uc, arena_start, arena_end);
        }
    }
    Ok(())
}

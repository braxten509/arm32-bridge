//! Dynamic linking (`dlopen`/`dlsym`/`dladdr`), unwind table lookup, and memory-map handlers.
//!
//! Used by `super::handler` to dispatch `dl*`, `eglGetProcAddress`, `dl_unwind_find_exidx`,
//! `mmap*`, `mremap`, `munmap`, `mprotect`, and `madvise`. Uses `super` errno helpers,
//! `super::super` (`handler_for`, `data_import`, `known_data_import`), `crate::engine::{elf, log,
//! memory, runtime}`, and `crate::translator::invalidate_library`.
//!
//! Main parts, in order: dlopen handle constants, `handler` dispatch (dynamic linking, unwind,
//! memory mapping), and lookup/mapping helper functions.

use super::super::{data_import, handler_for, known_data_import};
use super::{set_errno, sync_errno};
use crate::engine::runtime::{self, call_guest, mem, shared, stub_for, ArgSource, Handler, Ret, Shared, Uc};
use crate::engine::{elf, log, memory};
use crate::handler;
use crate::translator;

/// dlopen handle for phone libraries (and dlopen(NULL)).
const PHONE_HANDLE: u32 = 1;
/// dlopen handle of the shared loader's first game library.
const FIRST_LIBRARY_HANDLE: u32 = 0x100;

#[cfg(target_os = "android")]
extern "C" {
    fn android_get_application_target_sdk_version() -> libc::c_int;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- dynamic linking ----
        // A game library is really loaded (its lib<name>-arm32.so); its
        // handle is its loader index + FIRST_LIBRARY_HANDLE. Phone libraries
        // get PHONE_HANDLE: the bridge supplies their functions itself.
        "dlopen" => handler!(|uc, args| {
            let (name, _flags) = (args.u32(), args.u32());
            open_library(uc, name)
        }),
        "android_dlopen_ext" => handler!(|uc, args| {
            let (name, _flags, _extension_info) = (args.u32(), args.u32(), args.u32());
            open_library(uc, name)
        }),
        "dl_iterate_phdr" => handler!(|uc, args| {
            let (callback, data) = (args.u32(), args.u32());
            if callback == 0 {
                return Ret::U32(0);
            }
            let libraries: Vec<(String, u32, u32)> = elf::with_loader(|loader| {
                loader
                    .libraries
                    .iter()
                    .map(|library| (library.name.clone(), library.base, library.size))
                    .collect()
            });
            // ARM32 `struct dl_phdr_info`: { dlpi_addr: u32, dlpi_name: u32, dlpi_phdr: u32, dlpi_phnum: u16 }.
            const INFO_SIZE: u32 = 16;
            let info = runtime::heap().malloc(INFO_SIZE);
            if info == 0 {
                return Ret::U32(0);
            }
            let mut result = 0u32;
            for (library_name, base, size) in libraries {
                let (phdr_address, phdr_count) = program_headers(base, size);
                let guest_name = shared().cached_cstr(format!("dladdr:{library_name}"), &library_name);
                let memory = mem();
                memory.write_u32(info, base);
                memory.write_u32(info + 4, guest_name);
                memory.write_u32(info + 8, phdr_address);
                memory.write_u16(info + 12, phdr_count);
                memory.write_u16(info + 14, 0);
                match call_guest(uc, callback, &[info, INFO_SIZE, data]) {
                    Ok(value) if value as u32 == 0 => {}
                    Ok(value) => {
                        result = value as u32;
                        break;
                    }
                    Err(error) => {
                        log::line(&format!("[bridge] dl_iterate_phdr callback failed: {error}"));
                        break;
                    }
                }
            }
            runtime::heap().free(info);
            Ret::U32(result)
        }),
        "dlsym" | "dlvsym" => handler!(|uc, args| {
            let (handle, name) = (args.u32(), args.u32());
            if name == 0 {
                return Ret::U32(0);
            }
            let name = mem().string(name);
            // Waits while another thread is loading a library (or running its start-up code).
            let _dl = elf::lock_dl();
            // A game library's own symbol first (each part has its own JNI_OnLoad).
            let own = handle.checked_sub(FIRST_LIBRARY_HANDLE).and_then(|index| {
                elf::with_loader(|loader| {
                    loader
                        .libraries
                        .get(index as usize)
                        .and_then(|library| library.export(uc, &name))
                })
            });
            Ret::U32(own.unwrap_or_else(|| lookup_symbol(&name)))
        }),
        "android_get_application_target_sdk_version" => handler!(|uc, args| {
            #[cfg(target_os = "android")]
            {
                Ret::U32(unsafe { android_get_application_target_sdk_version() } as u32)
            }
            #[cfg(not(target_os = "android"))]
            {
                Ret::U32(28)
            }
        }),
        "__cfi_shadow_size" => handler!(|uc, args| Ret::U32(0)),
        "__cfi_slowpath" | "__cfi_slowpath_diag" => handler!(|uc, args| Ret::Void),
        // dladdr(address, info): which game library holds an address, and the nearest symbol at or
        // below it. Dl_info is { file name, base, symbol name, symbol address }.
        "dladdr" => handler!(|uc, args| {
            let (address, info) = (args.u32(), args.u32());
            let found = elf::with_loader(|loader| {
                let library = loader
                    .libraries
                    .iter()
                    .find(|library| (library.base..library.base + library.size).contains(&address))?;
                let symbol = library
                    .exports(uc)
                    .into_iter()
                    .filter(|(_, at)| *at <= address)
                    .max_by_key(|(_, at)| *at);
                Some((library.name.clone(), library.base, symbol))
            });
            let Some((name, base, symbol)) = found else {
                return Ret::U32(0);
            };
            let memory = mem();
            memory.write_u32(info, shared().cached_cstr(format!("dladdr:{name}"), &name));
            memory.write_u32(info + 4, base);
            match symbol {
                Some((symbol_name, at)) => {
                    memory.write_u32(
                        info + 8,
                        shared().cached_cstr(format!("dladdr:{symbol_name}"), &symbol_name),
                    );
                    memory.write_u32(info + 12, at);
                }
                None => {
                    memory.write_u32(info + 8, 0);
                    memory.write_u32(info + 12, 0);
                }
            }
            Ret::U32(1)
        }),
        "dlclose" => handler!(|uc, args| Ret::U32(0)),
        "dlerror" => handler!(|uc, args| Ret::U32(0)),
        "eglGetProcAddress" => handler!(|uc, args| {
            let name = mem().string(args.u32());
            Ret::U32(lookup_phone_symbol(&name))
        }),
        // Older ARM toolchains' name for dl_unwind_find_exidx.
        "dl_unwind_find_exidx" | "__gnu_Unwind_Find_exidx" => handler!(|uc, args| {
            let (pc, count_out) = (args.u32(), args.u32());
            for &(start, end, table, count) in &shared().state.unwind_tables {
                if pc >= start && pc < end {
                    mem().write_u32(count_out, count);
                    return Ret::U32(table);
                }
            }
            mem().write_u32(count_out, 0);
            Ret::U32(0)
        }),

        // ---- memory mapping ----
        // Memory blocks come from the guest heap, page aligned. File mappings are
        // private copies (writes don't reach the file).
        "mmap" | "mmap64" => handler!(|uc, args| {
            let (address, length, protection, flags, fd, offset) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            map_memory(uc, address, length, protection, flags, fd, offset as u64)
        }),
        "__mmap2" => handler!(|uc, args| {
            let (address, length, protection, flags, fd, pages) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            map_memory(
                uc,
                address,
                length,
                protection,
                flags,
                fd,
                pages as u64 * memory::PAGE as u64,
            )
        }),
        // Blocks are heap blocks: shrinking keeps the block, growing moves it (when
        // allowed) to a new one with the contents copied.
        "mremap" => handler!(|uc, args| {
            const MAP_FAILED: u32 = u32::MAX;
            const MREMAP_MAYMOVE: u32 = 1;
            let (old, old_length, new_length, flags) = (args.u32(), args.u32(), args.u32(), args.u32());
            let size = shared().state.mappings.get(&old).copied();
            let Some(size) = size else {
                set_errno(uc, libc::EFAULT);
                return Ret::U32(MAP_FAILED);
            };
            if new_length == 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(MAP_FAILED);
            }
            if page_round(new_length) <= size {
                // munmap of the new length frees the whole block later.
                shared().state.mappings.insert(old, page_round(new_length));
                return Ret::U32(old);
            }
            if flags & MREMAP_MAYMOVE == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(MAP_FAILED);
            }
            let new = match map_memory(
                uc,
                0,
                new_length,
                0,
                libc::MAP_ANONYMOUS as u32 | libc::MAP_PRIVATE as u32,
                u32::MAX,
                0,
            ) {
                Ret::U32(new) if new != MAP_FAILED => new,
                failed => return failed,
            };
            let kept = page_round(old_length).min(size) as usize;
            unsafe { std::ptr::copy_nonoverlapping(mem().host(old), mem().host(new), kept) };
            let mut shared = shared();
            shared.state.mappings.remove(&old);
            runtime::heap().free(old);
            Ret::U32(new)
        }),
        "munmap" => handler!(|uc, args| {
            let (address, length) = (args.u32(), args.u32());
            // Checked and removed in one go: of two threads unmapping the same block, only one frees it.
            let mut shared = shared();
            if shared.state.mappings.get(&address).copied() == Some(page_round(length)) {
                shared.state.mappings.remove(&address);
                runtime::heap().free(address);
            }
            // Part of a block: it stays in use until the whole block goes.
            Ret::U32(0)
        }),
        "mprotect" => handler!(|uc, args| {
            let (address, length, protection) = (args.u32(), args.u32(), args.u32());
            if protection & libc::PROT_EXEC as u32 != 0 && !memory::fixed(address) {
                log::line(&format!(
                    "[bridge] game made memory executable at {address:#x} ({length} bytes): code made while running"
                ));
            }
            // Library code or constants made writable: they may change now.
            // One at a time, so a second call for the same page returns only
            // after the first has dropped the old translations.
            static UNFIXING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _serial_guard = UNFIXING.lock().unwrap_or_else(|poison| poison.into_inner());
            let end = address.saturating_add(page_round(length));
            if protection & libc::PROT_WRITE as u32 != 0 && memory::unfix(address, end) {
                log::line(&format!(
                    "[bridge] game made read-only library memory writable at {address:#x} ({length} bytes): watched as made code from now on"
                ));
                runtime::note_code_change(address, end);
                translator::invalidate_library(uc, address, end);
            }
            Ret::U32(0)
        }),
        // MADV_DONTNEED empties anonymous memory; other advice changes nothing.
        "madvise" => handler!(|uc, args| {
            let (address, length, advice) = (args.u32(), args.u32(), args.u32());
            let shared = shared();
            if advice == libc::MADV_DONTNEED as u32 && inside_mapping(&shared, address, length) {
                unsafe { std::ptr::write_bytes(mem().host(address), 0, length as usize) };
            }
            Ret::U32(0)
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

/// Opens a guest library by name (or returns `PHONE_HANDLE` for system/null libraries).
fn open_library(uc: &mut Uc, name: u32) -> Ret {
    if name == 0 {
        return Ret::U32(PHONE_HANDLE);
    }
    let name = mem().string(name);
    match elf::open_by_name(uc, &name) {
        Some(Ok(index)) => {
            log::line(&format!("[bridge] game code opened {name}"));
            Ret::U32(FIRST_LIBRARY_HANDLE + index as u32)
        }
        Some(Err(error)) => {
            log::line(&format!("[bridge] game code could not open {name}: {error}"));
            Ret::U32(0)
        }
        None => {
            eprintln!("[bridge] dlopen({name})");
            Ret::U32(PHONE_HANDLE)
        }
    }
}

/// Reads the program header table address and count from a mapped 32-bit ELF image.
fn program_headers(base: u32, size: u32) -> (u32, u16) {
    if size < 52 {
        return (0, 0);
    }
    let memory = mem();
    if memory.read_u32(base) != u32::from_le_bytes(*b"\x7fELF") {
        return (0, 0);
    }
    let offset = memory.read_u32(base + 28);
    let count = memory.read_u16(base + 44);
    let end = offset.saturating_add((count as u32).saturating_mul(32));
    if offset == 0 || end > size {
        return (0, 0);
    }
    (base + offset, count)
}

/// Address for a symbol looked up at run time (dlsym):
/// a loaded game library's export, or a stand-in or data object if the bridge has one.
fn lookup_symbol(name: &str) -> u32 {
    if let Some(&address) = shared().guest_exports.get(name) {
        return address;
    }
    lookup_phone_symbol(name)
}

/// Phone-side symbol lookup for `eglGetProcAddress` and fallback `dlsym`.
///
/// Returns a bridge handler stub or data import, never a game export. Games sometimes keep global
/// variables named after GL extensions they fetch (such as `glGenVertexArraysOES`), so returning
/// a game export would make them jump into their own data.
fn lookup_phone_symbol(name: &str) -> u32 {
    if handler_for(name).is_some() {
        if super::super::gles::handler(name).is_some() && !super::super::gles::proc_available(name) {
            log::line(&format!(
                "[bridge] run-time lookup of {name}: not available on this phone"
            ));
            return 0;
        }
        if super::super::egl::NAMES.contains(&name) && !super::super::egl::proc_available(name) {
            log::line(&format!(
                "[bridge] run-time lookup of {name}: not available on this phone"
            ));
            return 0;
        }
        return stub_for(name);
    }
    // Data the bridge provides at load time (OpenSL ES interface IDs...) too.
    if known_data_import(name) {
        return data_import(name);
    }
    log::line(&format!("[bridge] run-time lookup of {name}: not available"));
    0
}

fn page_round(length: u32) -> u32 {
    length.saturating_add(memory::PAGE - 1) & !(memory::PAGE - 1)
}

/// Whether [address, address + length) lies inside one block mmap handed out.
fn inside_mapping(shared: &Shared, address: u32, length: u32) -> bool {
    shared
        .state
        .mappings
        .range(..=address)
        .next_back()
        .is_some_and(|(&start, &size)| address as u64 + length as u64 <= start as u64 + size as u64)
}

/// mmap for the guest: a page-aligned heap block, filled from `fd` for file mappings.
fn map_memory(uc: &mut Uc, address: u32, length: u32, _protection: u32, flags: u32, fd: u32, offset: u64) -> Ret {
    const MAP_FAILED: u32 = u32::MAX;
    let size = page_round(length);
    if length == 0 || size == 0 {
        set_errno(uc, libc::EINVAL);
        return Ret::U32(MAP_FAILED);
    }
    let anonymous = flags & libc::MAP_ANONYMOUS as u32 != 0;
    let start = if flags & libc::MAP_FIXED as u32 != 0 {
        // Only inside a block already handed out (allocators trim and reuse those).
        // Checked and cleared in one go, so the block can't be unmapped in between.
        let shared = shared();
        if !inside_mapping(&shared, address, size) {
            drop(shared);
            log::line(&format!(
                "[bridge] mmap at fixed address {address:#x} ({length} bytes) outside its blocks"
            ));
            set_errno(uc, libc::ENOMEM);
            return Ret::U32(MAP_FAILED);
        }
        unsafe { std::ptr::write_bytes(mem().host(address), 0, size as usize) };
        address
    } else {
        let block = runtime::heap().memalign(memory::PAGE, size);
        if block == 0 {
            set_errno(uc, libc::ENOMEM);
            return Ret::U32(MAP_FAILED);
        }
        unsafe { std::ptr::write_bytes(mem().host(block), 0, size as usize) };
        shared().state.mappings.insert(block, size);
        block
    };
    if !anonymous {
        let read = unsafe {
            libc::pread(
                fd as i32,
                mem().host(start).cast(),
                length as usize,
                offset as libc::off_t,
            )
        };
        if read < 0 {
            sync_errno(uc);
            if start != address {
                let mut shared = shared();
                shared.state.mappings.remove(&start);
                runtime::heap().free(start);
            }
            return Ret::U32(MAP_FAILED);
        }
    }
    Ret::U32(start)
}

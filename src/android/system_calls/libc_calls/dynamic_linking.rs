//! Dynamic linking (`dlopen`/`dlsym`/`dlclose`/`dlerror`/`dladdr`), TLS, and unwind handlers.
//!
//! Included as a private submodule of `super` (`linking_memory_map.rs`) and dispatched through
//! `linking_memory_map::handler`. Uses `crate::android::system_calls::{data_import, handler_for,
//! known_data_import, vulkan}`, `crate::engine::{elf, elf_modern, log, runtime}`, and `super`.
//!
//! Game libraries open into real loader handles (`FIRST_LIBRARY_HANDLE + index`); supported
//! bridged Android system libraries receive per-family handles (`CORE_HANDLE..=VULKAN_HANDLE`) so
//! `dlsym` stays scoped to that library family; unknown or unbridged optional system libraries
//! honestly return null (`0`) and populate the per-thread `dlerror()` message.
//!
//! Main parts, in order: handle/flag constants, per-thread `dlerror` state, `handler` dispatch,
//! `open_library`/`resolve_dlsym`/`system_library_handle` helpers, and unit tests.

use std::cell::{Cell, RefCell};

use super::super::super::{
    aaudio, activity, android, bitmap, data_import, egl, gles, handler_for, known_data_import, libc_calls, math,
    mediandk, openmaxal, signals, sles, sockets, threads, vulkan,
};
use crate::engine::runtime::{self, call_guest, mem, shared, stub_for, ArgSource, Handler, Ret, Uc};
use crate::engine::{elf, elf_modern, log};
use crate::game_tweaks::wraps;
use crate::handler;

/// `dlopen(NULL, flags)` handle representing the process global namespace.
const SELF_HANDLE: u32 = 1;
/// Bridged handle for core POSIX/C/C++/log system libraries.
const CORE_HANDLE: u32 = 2;
/// Bridged handle for `libEGL.so`.
const EGL_HANDLE: u32 = 3;
/// Bridged handle for `libGLES*.so`.
const GLES_HANDLE: u32 = 4;
/// Bridged handle for `libandroid.so`, `libnativewindow.so`, and `libjnigraphics.so`.
const ANDROID_HANDLE: u32 = 5;
/// Bridged handle for `libOpenSLES.so` and `libOpenMAXAL.so`.
const SLES_HANDLE: u32 = 6;
/// Bridged handle for `libaaudio.so`.
const AAUDIO_HANDLE: u32 = 7;
/// Bridged handle for `libmediandk.so`.
const MEDIANDK_HANDLE: u32 = 8;
/// Bridged handle for `libvulkan.so`.
const VULKAN_HANDLE: u32 = 9;
/// `dlopen` handle of the shared loader's first guest library.
const FIRST_LIBRARY_HANDLE: u32 = 0x100;
/// ARM32 bionic `RTLD_DEFAULT` (`(void*) -1`).
const RTLD_DEFAULT_ARM32: u32 = u32::MAX;
/// ARM32 bionic `RTLD_NEXT` (`(void*) -2`).
const RTLD_NEXT_ARM32: u32 = u32::MAX - 1;
/// ARM32 bionic `RTLD_NOLOAD` flag bit.
const RTLD_NOLOAD_ARM32: u32 = 0x0004;
/// ARM32 bionic `ANDROID_DLEXT_USE_LIBRARY_FD` flag in `android_dlextinfo.flags`.
const ANDROID_DLEXT_USE_LIBRARY_FD: u64 = 0x10;
/// Fixed per-thread guest scratch buffer size for `dlerror()` messages.
const DLERROR_BUFFER_BYTES: u32 = 256;

thread_local! {
    static LAST_DLERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    static DLERROR_SLOT: Cell<u32> = const { Cell::new(0) };
}

#[cfg(target_os = "android")]
extern "C" {
    fn android_get_application_target_sdk_version() -> libc::c_int;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "dlopen" => handler!(|uc, args| {
            let (name, flags) = (args.u32(), args.u32());
            open_library(uc, name, flags)
        }),
        "android_dlopen_ext" => handler!(|uc, args| {
            let (name, flags, extension_info) = (args.u32(), args.u32(), args.u32());
            if extension_info != 0 {
                let extension_flags = mem().read_u64(extension_info);
                if (extension_flags & ANDROID_DLEXT_USE_LIBRARY_FD) != 0 {
                    set_dlerror("android_dlopen_ext failed: FD-backed library loading is unsupported".to_string());
                    return Ret::U32(0);
                }
            }
            open_library(uc, name, flags)
        }),
        "dl_iterate_phdr" => handler!(|uc, args| {
            let (callback, data) = (args.u32(), args.u32());
            if callback == 0 {
                return Ret::U32(0);
            }
            let libraries: Vec<(String, u32, u32)> = elf::try_with_loader(|loader| {
                loader
                    .libraries
                    .iter()
                    .map(|library| (library.name.clone(), library.base, library.size))
                    .collect()
            })
            .unwrap_or_default();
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
            resolve_dlsym(uc, handle, name)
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
            let found = elf::try_with_loader(|loader| {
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
            })
            .flatten();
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
        "dlclose" => handler!(|uc, args| close_library(args.u32())),
        "dlerror" => handler!(|uc, _args| Ret::U32(take_dlerror())),
        "eglGetProcAddress" => handler!(|uc, args| {
            let name = mem().string(args.u32());
            Ret::U32(lookup_phone_symbol(&name))
        }),
        "__aeabi_read_tp" => handler!(|uc, _args| Ret::U32(runtime::thread_pointer(uc))),
        "__tls_get_addr" => handler!(|uc, args| {
            let index_address = args.u32();
            if index_address == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let module_id = memory.read_u32(index_address);
            let offset = memory.read_u32(index_address.wrapping_add(4));
            let handle = uc.get_data().identity.handle;
            let tls_block = uc.get_data().tls_block;
            Ret::U32(elf_modern::resolve_tls_address(handle, tls_block, module_id, offset))
        }),
        // AArch32 TLSDESC slot layout is `{ arg, entry }`, so r0 points directly to `arg`.
        elf_modern::TLSDESC_STUB_NAME => handler!(|uc, args| {
            let slot_address = args.u32();
            if slot_address == 0 {
                return Ret::U32(0);
            }
            let descriptor_id = mem().read_u32(slot_address);
            let handle = uc.get_data().identity.handle;
            let tls_block = uc.get_data().tls_block;
            let pointer = runtime::thread_pointer(uc);
            Ret::U32(elf_modern::resolve_tls_descriptor(
                handle,
                tls_block,
                pointer,
                descriptor_id,
            ))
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
        _ => None,
    }
}

/// Opens a guest library, returns a bridged system-library handle, or returns `0` with `dlerror`.
fn open_library(uc: &mut Uc, name: u32, flags: u32) -> Ret {
    if name == 0 {
        return Ret::U32(SELF_HANDLE);
    }
    let requested = mem().string(name);
    if requested.is_empty() {
        set_dlerror("dlopen failed: empty library name".to_string());
        return Ret::U32(0);
    }
    if (flags & RTLD_NOLOAD_ARM32) != 0 {
        if let Some(index) = elf::find_loaded_by_name(&requested) {
            return Ret::U32(FIRST_LIBRARY_HANDLE + index as u32);
        }
        if let Some(handle) = system_library_handle(&requested, cfg!(target_os = "android"), vulkan::is_loaded) {
            return Ret::U32(handle);
        }
        set_dlerror(format!("dlopen failed: library \"{requested}\" not loaded"));
        return Ret::U32(0);
    }
    match elf::open_by_name(uc, &requested) {
        Some(Ok(index)) => {
            log::line(&format!("[bridge] game code opened {requested}"));
            Ret::U32(FIRST_LIBRARY_HANDLE + index as u32)
        }
        Some(Err(error)) => {
            log::line(&format!("[bridge] game code could not open {requested}: {error}"));
            set_dlerror(format!("dlopen failed: {requested}: {error}"));
            Ret::U32(0)
        }
        None => {
            if let Some(handle) = system_library_handle(&requested, cfg!(target_os = "android"), vulkan::available) {
                log::line(&format!("[bridge] dlopen({requested}) -> bridged system library"));
                Ret::U32(handle)
            } else {
                log::line(&format!("[bridge] dlopen({requested}) -> not available (NULL)"));
                set_dlerror(format!("dlopen failed: library \"{requested}\" not found"));
                Ret::U32(0)
            }
        }
    }
}

fn resolve_dlsym(uc: &mut Uc, handle: u32, name: u32) -> Ret {
    if name == 0 {
        set_dlerror("dlsym failed: null symbol name".to_string());
        return Ret::U32(0);
    }
    let symbol = mem().string(name);
    // Waits while another thread is loading a library (or running its start-up code).
    let _dl = elf::lock_dl();
    let address = match handle {
        CORE_HANDLE..=VULKAN_HANDLE => lookup_system_symbol(handle, &symbol),
        RTLD_NEXT_ARM32 => {
            let phone = lookup_phone_symbol(&symbol);
            if phone != 0 {
                phone
            } else {
                shared().guest_exports.get(&symbol).copied().unwrap_or(0)
            }
        }
        0 | SELF_HANDLE | RTLD_DEFAULT_ARM32 => lookup_symbol(&symbol),
        _ if handle >= FIRST_LIBRARY_HANDLE => {
            let index = (handle - FIRST_LIBRARY_HANDLE) as usize;
            let lookup =
                elf::try_with_loader(|loader| loader.libraries.get(index).map(|library| library.export(uc, &symbol)))
                    .flatten();
            let Some(own) = lookup else {
                set_dlerror(format!("dlsym failed: invalid handle {handle:#x}"));
                return Ret::U32(0);
            };
            own.unwrap_or_else(|| lookup_symbol(&symbol))
        }
        _ => {
            set_dlerror(format!("dlsym failed: invalid handle {handle:#x}"));
            return Ret::U32(0);
        }
    };
    if address == 0 {
        set_dlerror(format!("undefined symbol: {symbol}"));
    }
    Ret::U32(address)
}

fn close_library(handle: u32) -> Ret {
    let valid = match handle {
        SELF_HANDLE | CORE_HANDLE..=VULKAN_HANDLE => true,
        _ if handle >= FIRST_LIBRARY_HANDLE => {
            let index = (handle - FIRST_LIBRARY_HANDLE) as usize;
            elf::try_with_loader(|loader| index < loader.libraries.len()).unwrap_or(false)
        }
        _ => false,
    };
    if valid {
        Ret::U32(0)
    } else {
        set_dlerror(format!("dlclose failed: invalid handle {handle:#x}"));
        Ret::U32(u32::MAX)
    }
}

fn set_dlerror(message: String) {
    LAST_DLERROR.with(|slot| *slot.borrow_mut() = Some(message));
}

fn take_dlerror() -> u32 {
    if !LAST_DLERROR.with(|slot| slot.borrow().is_some()) {
        return 0;
    }
    let buffer = DLERROR_SLOT.with(|slot| {
        let existing = slot.get();
        if existing != 0 {
            return existing;
        }
        let allocated = runtime::heap().malloc(DLERROR_BUFFER_BYTES);
        slot.set(allocated);
        allocated
    });
    if buffer == 0 {
        return 0;
    }
    let Some(message) = LAST_DLERROR.with(|slot| slot.borrow_mut().take()) else {
        return 0;
    };
    let cleaned = message.replace('\0', " ");
    let max_bytes = (DLERROR_BUFFER_BYTES - 1) as usize;
    let mut end = cleaned.len().min(max_bytes);
    while end > 0 && !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    let slice = &cleaned.as_bytes()[..end];
    let memory = mem();
    unsafe { std::ptr::copy_nonoverlapping(slice.as_ptr(), memory.host(buffer), slice.len()) };
    memory.write_u8(buffer + end as u32, 0);
    buffer
}

fn system_library_handle(requested: &str, android_target: bool, vulkan_ready: impl FnOnce() -> bool) -> Option<u32> {
    let basename = system_library_basename(requested)?;
    match basename {
        "libc.so" | "libc.so.6" | "libm.so" | "libm.so.6" | "libdl.so" | "libdl.so.2" | "libpthread.so"
        | "libpthread.so.0" | "librt.so" | "librt.so.1" | "libstdc++.so" | "libstdc++.so.6" | "liblog.so" => {
            Some(CORE_HANDLE)
        }
        "libGLES_CM.so" | "libGLESv1_CM.so" | "libGLESv1_CM.so.1" | "libGLESv2.so" | "libGLESv2.so.2"
        | "libGLESv3.so" | "libGLESv3.so.3" => Some(GLES_HANDLE),
        "libOpenSLES.so" => Some(SLES_HANDLE),
        "libEGL.so" | "libEGL.so.1" if android_target => Some(EGL_HANDLE),
        "libandroid.so" | "libnativewindow.so" | "libjnigraphics.so" if android_target => Some(ANDROID_HANDLE),
        "libOpenMAXAL.so" if android_target => Some(SLES_HANDLE),
        "libaaudio.so" if android_target => Some(AAUDIO_HANDLE),
        "libmediandk.so" if android_target => Some(MEDIANDK_HANDLE),
        "libvulkan.so" | "libvulkan.so.1" => (android_target && vulkan_ready()).then_some(VULKAN_HANDLE),
        _ => None,
    }
}

fn system_library_basename(requested: &str) -> Option<&str> {
    if requested.is_empty() || requested.contains('\\') || requested.split('/').any(|segment| segment == "..") {
        return None;
    }
    if !requested.contains('/') {
        return Some(requested);
    }
    if !elf::is_system_library_path(requested) {
        return None;
    }
    requested.rsplit('/').next().filter(|name| !name.is_empty())
}

fn handle_supports_symbol(handle: u32, name: &str) -> bool {
    let core_handler = threads::handler(name).is_some()
        || signals::handler(name).is_some()
        || sockets::handler(name).is_some()
        || libc_calls::handler(name).is_some()
        || math::handler(name).is_some()
        || wraps::handler(name).is_some();
    if core_handler {
        return true;
    }
    match handle {
        CORE_HANDLE => false,
        EGL_HANDLE | GLES_HANDLE => {
            (egl::handler(name).is_some() && egl::proc_available(name))
                || (gles::handler(name).is_some() && gles::proc_available(name))
        }
        ANDROID_HANDLE => {
            android::handler(name).is_some()
                || activity::handler(name).is_some()
                || bitmap::handler(name).is_some()
                || (egl::handler(name).is_some() && (!egl::NAMES.contains(&name) || egl::proc_available(name)))
        }
        SLES_HANDLE => sles::handler(name).is_some() || openmaxal::handler(name).is_some(),
        AAUDIO_HANDLE => aaudio::handler(name).is_some(),
        MEDIANDK_HANDLE => mediandk::handler(name).is_some(),
        VULKAN_HANDLE => vulkan::handler(name).is_some(),
        _ => false,
    }
}

fn handle_supports_data(handle: u32, name: &str) -> bool {
    if !known_data_import(name) {
        return false;
    }
    if name.starts_with("SL_IID_") || name.starts_with("XA_IID_") {
        return handle == SLES_HANDLE;
    }
    if name.starts_with("AMEDIAFORMAT_KEY_") {
        return handle == MEDIANDK_HANDLE;
    }
    true
}

fn lookup_system_symbol(handle: u32, name: &str) -> u32 {
    if handle_supports_symbol(handle, name) {
        return stub_for(name);
    }
    if handle_supports_data(handle, name) {
        return data_import(name);
    }
    log::line(&format!(
        "[bridge] run-time lookup of {name} on handle {handle:#x}: not available"
    ));
    0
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

/// Address for a symbol looked up at run time (`dlsym`):
/// a loaded game library's export, or a stand-in or data object if the bridge has one.
fn lookup_symbol(name: &str) -> u32 {
    if let Some(&address) = shared().guest_exports.get(name) {
        return address;
    }
    lookup_phone_symbol(name)
}

/// Phone-side symbol lookup for `eglGetProcAddress` and bridged system handles.
///
/// Returns a bridge handler stub or data import, never a game export. Games sometimes keep global
/// variables named after GL extensions they fetch (such as `glGenVertexArraysOES`), so returning
/// a game export would make them jump into their own data.
fn lookup_phone_symbol(name: &str) -> u32 {
    if handler_for(name).is_some() {
        if super::super::super::gles::handler(name).is_some() && !super::super::super::gles::proc_available(name) {
            log::line(&format!(
                "[bridge] run-time lookup of {name}: not available on this phone"
            ));
            return 0;
        }
        if super::super::super::egl::NAMES.contains(&name) && !super::super::super::egl::proc_available(name) {
            log::line(&format!(
                "[bridge] run-time lookup of {name}: not available on this phone"
            ));
            return 0;
        }
        return stub_for(name);
    }
    if known_data_import(name) {
        return data_import(name);
    }
    log::line(&format!("[bridge] run-time lookup of {name}: not available"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_system_libraries_are_accepted_and_unknown_ones_rejected() {
        let vulkan_probed = Cell::new(false);
        let probe_vulkan = || {
            vulkan_probed.set(true);
            true
        };
        assert_eq!(system_library_handle("libc.so", true, probe_vulkan), Some(CORE_HANDLE));
        assert_eq!(
            system_library_handle("/system/lib/libEGL.so", true, probe_vulkan),
            Some(EGL_HANDLE)
        );
        assert_eq!(
            system_library_handle("/apex/com.android.runtime/lib/bionic/libc.so", true, probe_vulkan),
            Some(CORE_HANDLE)
        );
        assert_eq!(
            system_library_handle("libGLESv3.so", false, probe_vulkan),
            Some(GLES_HANDLE)
        );
        assert_eq!(
            system_library_handle("libOpenSLES.so", false, probe_vulkan),
            Some(SLES_HANDLE)
        );
        assert_eq!(
            system_library_handle("libaaudio.so", true, probe_vulkan),
            Some(AAUDIO_HANDLE)
        );
        // Unrelated lookups must never touch the Vulkan loader probe.
        assert!(!vulkan_probed.get());

        // Non-Android targets honestly reject Android-only libraries.
        assert_eq!(system_library_handle("libaaudio.so", false, || true), None);
        assert_eq!(system_library_handle("libEGL.so", false, || true), None);
        assert_eq!(system_library_handle("libandroid.so", false, || true), None);
        assert_eq!(system_library_handle("libvulkan.so", false, || true), None);

        // Vulkan depends lazily on runtime availability.
        assert_eq!(
            system_library_handle("libvulkan.so", true, probe_vulkan),
            Some(VULKAN_HANDLE)
        );
        assert!(vulkan_probed.get());
        assert_eq!(system_library_handle("libvulkan.so", true, || false), None);

        // Optional / private / non-system libraries must return NULL instead of a fake handle.
        assert_eq!(system_library_handle("libcamera2ndk.so", true, || true), None);
        assert_eq!(system_library_handle("libvulkan_wrapper.so", true, || true), None);
        assert_eq!(system_library_handle("libgui.so", true, || true), None);
        assert_eq!(system_library_handle("libqti_performance.so", true, || true), None);
        assert_eq!(
            system_library_handle("/data/user/0/example/lib/libc.so", true, || true),
            None
        );
        assert_eq!(
            system_library_handle("/system/lib/../../tmp/libc.so", true, || true),
            None
        );
        assert_eq!(system_library_handle("", true, || true), None);
    }

    #[test]
    fn system_handles_scope_symbols_to_their_library_family() {
        assert!(handle_supports_symbol(CORE_HANDLE, "malloc"));
        assert!(!handle_supports_symbol(CORE_HANDLE, "glClear"));
        assert!(handle_supports_symbol(GLES_HANDLE, "glClear"));
        assert!(!handle_supports_symbol(VULKAN_HANDLE, "glClear"));
        assert!(!handle_supports_symbol(AAUDIO_HANDLE, "glClear"));
        assert!(handle_supports_data(SLES_HANDLE, "SL_IID_ENGINE"));
        assert!(!handle_supports_data(CORE_HANDLE, "SL_IID_ENGINE"));
        assert!(handle_supports_data(MEDIANDK_HANDLE, "AMEDIAFORMAT_KEY_MIME"));
        assert!(!handle_supports_data(VULKAN_HANDLE, "AMEDIAFORMAT_KEY_MIME"));
    }

    #[test]
    fn invalid_guest_handle_before_loader_setup_sets_dlerror_without_panicking() {
        LAST_DLERROR.with(|slot| *slot.borrow_mut() = None);
        assert!(matches!(close_library(FIRST_LIBRARY_HANDLE + 7), Ret::U32(u32::MAX)));
        let error = LAST_DLERROR.with(|slot| slot.borrow_mut().take());
        assert!(error
            .as_deref()
            .is_some_and(|message| message.contains("invalid handle")));
    }

    #[test]
    fn dlerror_message_is_consumed_once_per_thread() {
        set_dlerror("dlopen failed: library \"libmissing.so\" not found".to_string());
        let first = LAST_DLERROR.with(|slot| slot.borrow_mut().take());
        let second = LAST_DLERROR.with(|slot| slot.borrow_mut().take());
        assert_eq!(
            first.as_deref(),
            Some("dlopen failed: library \"libmissing.so\" not found")
        );
        assert_eq!(second, None);
    }
}

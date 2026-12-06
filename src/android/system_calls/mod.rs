//! Host implementations of 32-bit Android system functions and imported data objects.
//!
//! Used by `crate::engine::{elf, runtime}`, `src/main.rs`, `crate::iphone_32bit`, and
//! `ios/` (via the `imports` re-export) to dispatch phone calls from guest code. Uses
//! `crate::engine::{elf, log, memory, runtime}`, `crate::game_tweaks::wraps`, and its submodules.
//!
//! Main parts, in order: submodule exports, `HostFile` and `State` shared state, the `handler!`
//! macro, `handler_for` / `missing_imports` / `phone_handles`, and `data_import` tables.

pub mod aaudio;
mod aaudio_host;
pub mod activity;
mod address_formats;
pub mod android;
pub mod bitmap;
mod dns_checks;
mod dns_codecs;
mod dns_nameser;
mod dns_nameser_format;
mod dns_nameser_names;
mod dns_packets;
mod dns_resolver;
mod dns_symbols;
pub mod egl;
pub mod gles;
mod gles_generated;
pub mod java_cache;
pub mod jni;
pub mod jni_host;
pub mod libc_calls;
pub mod math;
pub mod mediandk;
mod network_tables;
mod network_tables_api28;
pub mod openmaxal;
mod openmaxal_data;
mod openmaxal_tables;
pub mod printf;
pub mod s3tc;
pub mod scanf;
mod signal_helpers;
pub mod signals;
mod signals_api28;
mod signals_extra;
pub mod sles;
mod socket_control;
mod socket_messages;
pub mod sockets;
pub mod threads;
pub mod vulkan;
#[cfg(target_os = "android")]
mod vulkan_generated;

use std::collections::HashMap;

use crate::engine::runtime::{mem, shared, Handler};
use crate::engine::{elf, log, memory, runtime};
use crate::game_tweaks::wraps;

/// A guest FILE* maps to one of these.
#[derive(Clone, Copy)]
pub enum HostFile {
    /// stdin/stdout/stderr: written straight to the file descriptor.
    Descriptor(i32),
    Stream(usize),
}

#[derive(Default)]
pub struct State {
    pub files: HashMap<u32, HostFile>,
    pub directories: HashMap<u32, (usize, u32)>,
    pub threads: threads::Threads,
    pub signals: signals::Signals,
    pub at_exit: Vec<(u32, u32)>,
    pub fini_array: u32,
    pub at_quick_exit: Vec<u32>,
    pub abort_message: Option<String>,
    pub strtok_next: usize,
    pub static_tm: u32,
    pub static_asctime: u32,
    pub static_text: u32,
    pub progname_guest: u32,
    pub getopt: libc_calls::GetoptState,
    /// gethostbyname's result area (one for the whole game, like bionic's).
    pub hostent: u32,
    /// getservbyport's result area.
    pub servent: u32,
    /// getprotobyname / getprotobynumber result area.
    pub protoent: u32,
    /// Shared static guest buffers for legacy network, DNS, and system table helpers.
    pub ether_aton_buffer: u32,
    pub ether_ntoa_buffer: u32,
    pub nsap_buffer: u32,
    pub loc_buffer: u32,
    pub hostalias_buffer: u32,
    pub passwd_buffer: u32,
    pub group_buffer: u32,
    pub mntent_buffer: u32,
    pub res_qhook: u32,
    pub res_rhook: u32,
    pub data_imports: HashMap<String, u32>,
    /// Data imports the bridge doesn't know (given zero bytes).
    pub unknown_data: Vec<String>,
    /// (start, end, exidx address, exidx entry count) per loaded library.
    pub unwind_tables: Vec<(u32, u32, u32, u32)>,
    pub jni: jni::Jni,
    pub jni_refs: jni_host::Refs,
    pub assets: android::Assets,
    pub sound: sles::Sound,
    /// Blocks handed out by mmap: start -> length (page multiples).
    pub mappings: std::collections::BTreeMap<u32, u32>,
    /// setitimer's three timers (ITIMER_REAL, _VIRTUAL, _PROF), as the guest's
    /// struct itimerval words: interval seconds and microseconds, then value.
    pub timers: [[u32; 4]; 3],
}

/// Wraps a closure body as a `Handler` with the right parameter types.
#[macro_export]
macro_rules! handler {
    (|$uc:ident, $args:ident| $body:expr) => {{
        #[allow(unused_variables, unused_mut)]
        let function: $crate::engine::runtime::Handler =
            |$uc: &mut $crate::engine::runtime::Uc, $args: &mut $crate::engine::runtime::Args| $body;
        Some(function)
    }};
}

pub fn handler_for(name: &str) -> Option<Handler> {
    if let Some(jni_name) = name.strip_prefix("jni:") {
        return jni::handler(jni_name);
    }
    threads::handler(name)
        .or_else(|| signals::handler(name))
        .or_else(|| sockets::handler(name))
        .or_else(|| libc_calls::handler(name))
        .or_else(|| math::handler(name))
        .or_else(|| gles::handler(name))
        .or_else(|| android::handler(name))
        .or_else(|| bitmap::handler(name))
        .or_else(|| activity::handler(name))
        .or_else(|| egl::handler(name))
        .or_else(|| sles::handler(name))
        .or_else(|| openmaxal::handler(name))
        .or_else(|| aaudio::handler(name))
        .or_else(|| mediandk::handler(name))
        .or_else(|| vulkan::handler(name))
        .or_else(|| wraps::handler(name))
}

/// Loads 32-bit libraries (and the game libraries next to them) without
/// running them, and returns the phone functions and data they import that
/// the bridge has no handler for, sorted.
pub fn missing_imports(paths: &[std::path::PathBuf]) -> Result<Vec<String>, String> {
    runtime::init(false);
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    jni::create_vm(uc);
    let directories = paths
        .iter()
        .map(|path| path.parent().map(std::path::PathBuf::from).unwrap_or_default())
        .collect();
    let mut loader = elf::Loader::new(directories);
    for path in paths {
        loader.load(uc, path)?;
    }
    let mut missing: Vec<String> = runtime::stubs()
        .iter()
        .filter(|stub| !stub.name.starts_with("jni:") && !phone_handles(stub.name))
        .map(|stub| stub.name.to_string())
        .collect();
    missing.extend(shared().state.unknown_data.iter().cloned());
    missing.sort_unstable();
    missing.dedup();
    Ok(missing)
}

/// Whether the phone build of the bridge handles `name` (the PC build lacks
/// the phone-only parts).
pub fn phone_handles(name: &str) -> bool {
    handler_for(name).is_some()
        || android::NAMES.contains(&name)
        || bitmap::NAMES.contains(&name)
        || egl::NAMES.contains(&name)
        || activity::NAMES.contains(&name)
        || aaudio::NAMES.contains(&name)
        || mediandk::NAMES.contains(&name)
        || vulkan::NAMES.contains(&name)
}

/// 32-bit bionic `struct __sFILE` size and header offsets read by pre-API-24 inline stdio macros.
pub(in crate::android::system_calls) const BIONIC_FILE_SIZE: u32 = 84;
pub(in crate::android::system_calls) const BIONIC_FILE_FLAGS_OFFSET: u32 = 12;
pub(in crate::android::system_calls) const BIONIC_FILE_DESCRIPTOR_OFFSET: u32 = 14;
pub(in crate::android::system_calls) const BIONIC_FILE_EOF: u16 = 0x0020;
pub(in crate::android::system_calls) const BIONIC_FILE_ERROR: u16 = 0x0040;
const SIGNAL_SHORT_NAMES: [&str; 31] = [
    "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "BUS", "FPE", "KILL", "USR1", "SEGV", "USR2", "PIPE", "ALRM", "TERM",
    "STKFLT", "CHLD", "CONT", "STOP", "TSTP", "TTIN", "TTOU", "URG", "XCPU", "XFSZ", "VTALRM", "PROF", "WINCH", "IO",
    "PWR", "SYS",
];

/// Whether `data_import` has real data for `name` (not just zero bytes).
pub fn known_data_import(name: &str) -> bool {
    name.starts_with("SL_IID_")
        || name.starts_with("XA_IID_")
        || name.starts_with("AMEDIAFORMAT_KEY_")
        || matches!(
            name,
            "__sF"
                | "stdin"
                | "stdout"
                | "stderr"
                | "__stack_chk_guard"
                | "_ctype_"
                | "_tolower_tab_"
                | "_toupper_tab_"
                | "__page_size"
                | "__isthreaded"
                | "__progname"
                | "sys_siglist"
                | "sys_signame"
                | "environ"
                | "timezone"
                | "daylight"
                | "tzname"
                | "optarg"
                | "opterr"
                | "optind"
                | "optopt"
                | "optreset"
                | "signgam"
                | "__fe_dfl_env"
                | "_ZSt7nothrow"
                | "__p_class_syms"
                | "__p_type_syms"
                | "in6addr_any"
                | "in6addr_loopback"
                | "error_message_count"
                | "error_one_per_line"
                | "error_print_progname"
                | "__malloc_hook"
                | "__realloc_hook"
                | "__free_hook"
                | "__memalign_hook"
        )
}

/// Guest address for a data object the game imports (stdio, ctype tables...).
pub fn data_import(name: &str) -> u32 {
    if let Some(&address) = shared().state.data_imports.get(name) {
        return address;
    }
    if name.starts_with("SL_IID_") {
        let address = sles::interface_id_import(name);
        // Another thread may have made it meanwhile: everyone uses the first.
        return *shared().state.data_imports.entry(name.to_string()).or_insert(address);
    }
    if name.starts_with("XA_IID_") {
        let address = openmaxal::interface_id_import(name);
        return *shared().state.data_imports.entry(name.to_string()).or_insert(address);
    }
    if name.starts_with("AMEDIAFORMAT_KEY_") {
        let address = mediandk::format_key_import(name);
        return *shared().state.data_imports.entry(name.to_string()).or_insert(address);
    }
    let mut runtime = shared();
    if let Some(&address) = runtime.state.data_imports.get(name) {
        return address; // another thread made it meanwhile
    }
    let memory = mem();
    let address = match name {
        "__sF" => ensure_standard_files(&mut runtime),
        "stdin" | "stdout" | "stderr" => {
            let base = ensure_standard_files(&mut runtime);
            let offset = match name {
                "stdin" => 0,
                "stdout" => BIONIC_FILE_SIZE,
                _ => BIONIC_FILE_SIZE * 2,
            };
            let slot = runtime.misc_alloc(4, 4);
            memory.write_u32(slot, base + offset);
            slot
        }
        "__stack_chk_guard" => {
            let address = runtime.misc_alloc(4, 4);
            let mut guard = [0u8; 4];
            unsafe { libc::getrandom(guard.as_mut_ptr().cast(), 4, 0) };
            memory.write_bytes(address, &guard);
            address
        }
        "_ctype_" => {
            // bionic: `const char* _ctype_`, indexed as (_ctype_ + 1)[byte].
            let table = runtime.misc_alloc(257, 4);
            for byte in 0u8..=255 {
                memory.write_u8(table + 1 + byte as u32, ctype_flags(byte));
            }
            let pointer = runtime.misc_alloc(4, 4);
            memory.write_u32(pointer, table);
            pointer
        }
        // Old bionic exported the page size as data (`unsigned int __page_size`).
        "__page_size" => {
            let address = runtime.misc_alloc(4, 4);
            memory.write_u32(address, memory::PAGE);
            address
        }
        "__isthreaded" | "opterr" | "optind" => {
            let address = runtime.misc_alloc(4, 4);
            memory.write_u32(address, 1);
            address
        }
        "__progname" => {
            let text = if runtime.state.progname_guest != 0 {
                runtime.state.progname_guest
            } else {
                let default_name = runtime.misc_cstr("arm32-bridge");
                runtime.state.progname_guest = default_name;
                default_name
            };
            let slot = runtime.misc_alloc(4, 4);
            memory.write_u32(slot, text);
            slot
        }
        "optarg" | "optopt" | "optreset" | "timezone" | "daylight" | "environ" => {
            let address = runtime.misc_alloc(4, 4);
            memory.write_u32(address, 0);
            address
        }
        "tzname" => {
            let address = runtime.misc_alloc(8, 4);
            memory.write_u64(address, 0);
            address
        }
        // `const char* const sys_siglist[NSIG]`: each signal's description (NSIG is 65 on 32-bit ARM).
        "sys_siglist" => {
            const NSIG: u32 = 65;
            let table = runtime.misc_alloc(NSIG * 4, 4);
            for signal in 1..NSIG as i32 {
                let text = unsafe { std::ffi::CStr::from_ptr(libc::strsignal(signal)) }
                    .to_bytes()
                    .to_vec();
                let string = runtime.misc_alloc(text.len() as u32 + 1, 1);
                memory.write_bytes(string, &text);
                memory.write_u8(string + text.len() as u32, 0);
                memory.write_u32(table + signal as u32 * 4, string);
            }
            table
        }
        // `const char* const sys_signame[NSIG]`: short BSD names ("HUP".."SYS") for signals 1..31.
        "sys_signame" => {
            const NSIG: u32 = 65;
            let table = runtime.misc_alloc(NSIG * 4, 4);
            for (index, short_name) in SIGNAL_SHORT_NAMES.iter().enumerate() {
                let string = runtime.misc_cstr(short_name);
                memory.write_u32(table + (index as u32 + 1) * 4, string);
            }
            table
        }
        "_tolower_tab_" | "_toupper_tab_" => {
            let table = runtime.misc_alloc(257 * 2, 4);
            memory.write_u16(table, (-1i16) as u16);
            for byte in 0u8..=255 {
                let mapped = if name == "_tolower_tab_" {
                    byte.to_ascii_lowercase()
                } else {
                    byte.to_ascii_uppercase()
                };
                memory.write_u16(table + 2 + byte as u32 * 2, mapped as u16);
            }
            let pointer = runtime.misc_alloc(4, 4);
            memory.write_u32(pointer, table);
            pointer
        }
        "signgam"
        | "__fe_dfl_env"
        | "_ZSt7nothrow"
        | "error_message_count"
        | "error_one_per_line"
        | "error_print_progname"
        | "__malloc_hook"
        | "__realloc_hook"
        | "__free_hook"
        | "__memalign_hook" => {
            let address = runtime.misc_alloc(4, 4);
            memory.write_u32(address, 0);
            address
        }
        "in6addr_any" => {
            let address = runtime.misc_alloc(16, 4);
            memory.write_bytes(address, &[0u8; 16]);
            address
        }
        "in6addr_loopback" => {
            let address = runtime.misc_alloc(16, 4);
            let mut bytes = [0u8; 16];
            bytes[15] = 1;
            memory.write_bytes(address, &bytes);
            address
        }
        "__p_class_syms" => dns_symbols::write_class_syms(&mut runtime),
        "__p_type_syms" => dns_symbols::write_type_syms(&mut runtime),
        _ => {
            log::line(&format!("[bridge] unknown data import {name}; giving it 64 zero bytes"));
            runtime.state.unknown_data.push(name.to_string());
            runtime.misc_alloc(64, 8)
        }
    };
    runtime.state.data_imports.insert(name.to_string(), address);
    drop(runtime);
    match name {
        "timezone" | "daylight" | "tzname" => libc_calls::sync_timezone_globals(),
        "environ" => libc_calls::write_guest_environ_slot(address),
        "__malloc_hook" => {
            let default_hook = runtime::stub_for("__default_malloc_hook");
            mem().write_u32(address, default_hook);
            libc_calls::register_malloc_hook_slot("__malloc_hook", address, default_hook);
        }
        "__realloc_hook" => {
            let default_hook = runtime::stub_for("__default_realloc_hook");
            mem().write_u32(address, default_hook);
            libc_calls::register_malloc_hook_slot("__realloc_hook", address, default_hook);
        }
        "__free_hook" => {
            let default_hook = runtime::stub_for("__default_free_hook");
            mem().write_u32(address, default_hook);
            libc_calls::register_malloc_hook_slot("__free_hook", address, default_hook);
        }
        "__memalign_hook" => {
            let default_hook = runtime::stub_for("__default_memalign_hook");
            mem().write_u32(address, default_hook);
            libc_calls::register_malloc_hook_slot("__memalign_hook", address, default_hook);
        }
        _ => {}
    }
    address
}

fn ensure_standard_files(runtime: &mut runtime::Shared) -> u32 {
    if let Some(&base) = runtime.state.data_imports.get("__sF") {
        return base;
    }
    let base = runtime.misc_alloc(BIONIC_FILE_SIZE * 3, 8);
    let memory = mem();
    for descriptor in 0..3u32 {
        let file = base + descriptor * BIONIC_FILE_SIZE;
        memory.write_u16(file + BIONIC_FILE_FLAGS_OFFSET, 0);
        memory.write_u16(file + BIONIC_FILE_DESCRIPTOR_OFFSET, descriptor as i16 as u16);
        runtime
            .state
            .files
            .insert(file, HostFile::Descriptor(descriptor as i32));
    }
    runtime.state.data_imports.insert("__sF".to_string(), base);
    base
}

/// bionic/BSD ctype bits: _U 1, _L 2, _N 4, _S 8, _P 0x10, _C 0x20, _X 0x40, _B 0x80.
fn ctype_flags(byte: u8) -> u8 {
    if byte > 127 {
        return 0;
    }
    let mut flags = 0;
    if byte.is_ascii_uppercase() {
        flags |= 0x01;
    }
    if byte.is_ascii_lowercase() {
        flags |= 0x02;
    }
    if byte.is_ascii_digit() {
        flags |= 0x04;
    }
    if byte == b' ' || (9..=13).contains(&byte) {
        flags |= 0x08;
    }
    if byte.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if byte.is_ascii_control() {
        flags |= 0x20;
    }
    if byte.is_ascii_hexdigit() && !byte.is_ascii_digit() {
        flags |= 0x40;
    }
    if byte == b' ' {
        flags |= 0x80;
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_window_bitmap_and_graphics_tables_resolve() {
        for name in bitmap::NAMES
            .iter()
            .chain(android::NAMES.iter())
            .chain(activity::NAMES.iter())
            .chain(egl::NAMES.iter())
        {
            assert!(phone_handles(name), "{name} missing from phone_handles");
            #[cfg(target_os = "android")]
            assert!(handler_for(name).is_some(), "{name} missing from handler_for");
        }
        for name in [
            "AndroidBitmap_lockPixels",
            "AAsset_seek64",
            "AConfiguration_setDensity",
            "AStorageManager_mountObb",
            "AMotionEvent_getHistoricalAxisValue",
            "ANativeWindow_lock",
            "ASensorManager_getDefaultSensorEx",
            "eglCreateImageKHR",
        ] {
            assert!(phone_handles(name), "{name} missing from phone_handles");
        }
        for name in [
            "glEGLImageTargetTexture2DOES",
            "glObjectPtrLabel",
            "glVertexPointerBounds",
            "glDebugMessageCallbackKHR",
            "glGetProgramBinaryOES",
        ] {
            assert!(phone_handles(name), "{name} missing from phone_handles");
            assert!(handler_for(name).is_some(), "{name} missing from handler_for");
        }
    }
}

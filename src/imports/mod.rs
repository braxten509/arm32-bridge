//! Host implementations of the functions and data a 32-bit Android library
//! imports from the phone (libc, libm, liblog, libdl, JNI, ...).

pub mod jni;
pub mod jni_host;
pub mod threads;
pub mod libc_calls;
pub mod math;
pub mod printf;
pub mod scanf;
pub mod sles;
pub mod gles;
pub mod s3tc;
mod gles_generated;
pub mod android;
pub mod activity;
pub mod egl;
pub mod signals;
pub mod sockets;
pub mod java_cache;

use std::collections::HashMap;

use crate::runtime::{mem, shared, Handler};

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
    pub strtok_next: usize,
    pub static_tm: u32,
    pub static_text: u32,
    /// gethostbyname's result area (one for the whole game, like bionic's).
    pub hostent: u32,
    /// getservbyport's result area.
    pub servent: u32,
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
        let function: $crate::runtime::Handler =
            |$uc: &mut $crate::runtime::Uc, $args: &mut $crate::runtime::Args| $body;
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
        .or_else(|| activity::handler(name))
        .or_else(|| egl::handler(name))
        .or_else(|| sles::handler(name))
        .or_else(|| crate::wraps::handler(name))
}

/// Loads 32-bit libraries (and the game libraries next to them) without
/// running them, and returns the phone functions and data they import that
/// the bridge has no handler for, sorted.
pub fn missing_imports(paths: &[std::path::PathBuf]) -> Result<Vec<String>, String> {
    crate::runtime::init(false);
    let _lock = crate::runtime::hold_gil();
    let uc = crate::runtime::engine();
    jni::create_vm(uc);
    let directories = paths.iter().map(|path| path.parent().map(std::path::PathBuf::from).unwrap_or_default()).collect();
    let mut loader = crate::elf::Loader::new(directories);
    for path in paths {
        loader.load(uc, path)?;
    }
    let mut missing: Vec<String> = crate::runtime::stubs()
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
        || egl::NAMES.contains(&name)
        || activity::NAMES.contains(&name)
}

const BIONIC_FILE_SIZE: u32 = 84;

/// Older 32-bit bionic headers exposed FILE::_file as a signed short.
fn write_file_descriptor(memory: crate::mem::GuestMem, file: u32, descriptor: i32) {
    const FILE_DESCRIPTOR_OFFSET: u32 = 14;
    let descriptor = i16::try_from(descriptor).unwrap_or(-1);
    memory.write_u16(file + FILE_DESCRIPTOR_OFFSET, descriptor as u16);
}

/// Whether `data_import` has real data for `name` (not just zero bytes).
pub fn known_data_import(name: &str) -> bool {
    name.starts_with("SL_IID_")
        || matches!(name, "__sF" | "__stack_chk_guard" | "_ctype_" | "_tolower_tab_" | "_toupper_tab_" | "__page_size" | "sys_siglist")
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
    let mut runtime = shared();
    if let Some(&address) = runtime.state.data_imports.get(name) {
        return address; // another thread made it meanwhile
    }
    let memory = mem();
    let address = match name {
        "__sF" => {
            let base = runtime.misc_alloc(BIONIC_FILE_SIZE * 3, 8);
            for fd in 0..3 {
                let file = base + fd * BIONIC_FILE_SIZE;
                write_file_descriptor(memory, file, fd as i32);
                runtime.state.files.insert(file, HostFile::Descriptor(fd as i32));
            }
            base
        }
        "__stack_chk_guard" => {
            let address = runtime.misc_alloc(4, 4);
            let mut guard = [0u8; 4];
            unsafe { libc::getrandom(guard.as_mut_ptr().cast(), 4, 0) };
            memory.write_bytes(address, &guard);
            address
        }
        "_ctype_" => {
            // bionic: `const char* _ctype_`, indexed as (_ctype_ + 1)[c].
            let table = runtime.misc_alloc(257, 4);
            for c in 0u8..=255 {
                memory.write_u8(table + 1 + c as u32, ctype_flags(c));
            }
            let pointer = runtime.misc_alloc(4, 4);
            memory.write_u32(pointer, table);
            pointer
        }
        // Old bionic exported the page size as data (`unsigned int __page_size`).
        "__page_size" => {
            let address = runtime.misc_alloc(4, 4);
            memory.write_u32(address, crate::mem::PAGE);
            address
        }
        // `const char* const sys_siglist[NSIG]`: each signal's description (NSIG is 65 on 32-bit ARM).
        "sys_siglist" => {
            const NSIG: u32 = 65;
            let table = runtime.misc_alloc(NSIG * 4, 4);
            for signal in 1..NSIG as i32 {
                let text = unsafe { std::ffi::CStr::from_ptr(libc::strsignal(signal)) }.to_bytes().to_vec();
                let string = runtime.misc_alloc(text.len() as u32 + 1, 1);
                memory.write_bytes(string, &text);
                memory.write_u8(string + text.len() as u32, 0);
                memory.write_u32(table + signal as u32 * 4, string);
            }
            table
        }
        "_tolower_tab_" | "_toupper_tab_" => {
            let table = runtime.misc_alloc(257 * 2, 4);
            memory.write_u16(table, (-1i16) as u16);
            for c in 0u8..=255 {
                let mapped = if name == "_tolower_tab_" { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
                memory.write_u16(table + 2 + c as u32 * 2, mapped as u16);
            }
            let pointer = runtime.misc_alloc(4, 4);
            memory.write_u32(pointer, table);
            pointer
        }
        _ => {
            crate::log::line(&format!("[bridge] unknown data import {name}; giving it 64 zero bytes"));
            runtime.state.unknown_data.push(name.to_string());
            runtime.misc_alloc(64, 8)
        }
    };
    runtime.state.data_imports.insert(name.to_string(), address);
    address
}

/// bionic/BSD ctype bits: _U 1, _L 2, _N 4, _S 8, _P 0x10, _C 0x20, _X 0x40, _B 0x80.
fn ctype_flags(c: u8) -> u8 {
    if c > 127 {
        return 0;
    }
    let mut flags = 0;
    if c.is_ascii_uppercase() {
        flags |= 0x01;
    }
    if c.is_ascii_lowercase() {
        flags |= 0x02;
    }
    if c.is_ascii_digit() {
        flags |= 0x04;
    }
    if c == b' ' || (9..=13).contains(&c) {
        flags |= 0x08;
    }
    if c.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if c.is_ascii_control() {
        flags |= 0x20;
    }
    if c.is_ascii_hexdigit() && !c.is_ascii_digit() {
        flags |= 0x40;
    }
    if c == b' ' {
        flags |= 0x80;
    }
    flags
}

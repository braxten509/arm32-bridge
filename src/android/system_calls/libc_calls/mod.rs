//! `libc`, `libdl`, and `liblog` host implementations for 32-bit ARM Android callers.
//!
//! Used by `super::handler_for` and `ios/src/guest32/`. Uses `crate::engine::runtime` and splits
//! handlers by domain across `memory_strings`, `characters_format`, `stdio_streams`,
//! `files_directories`, `process_time`, and `linking_memory_map`.
//!
//! Guest pointers are 32-bit addresses mapped to host pointers via `mem().host`; `long`, `size_t`,
//! `time_t`, and `off_t` are 32-bit, and structs containing longs or pointers are converted field
//! by field.
//!
//! Main parts, in order: domain submodules, `handler` dispatch chain, and shared errno/memory/text
//! helpers used across the submodules.

mod api28_files_tty;
mod api28_iconv_catalog;
mod api28_io_system;
mod api28_search_glob;
mod api28_tables;
mod ashmem;
mod characters_format;
mod directory_walk;
mod environment;
mod event_waits;
mod events_termios;
mod file_tree_stream;
mod files_directories;
mod filesystem_control;
mod filesystem_extra;
mod fortify_checks;
mod getopt;
mod gnu_helpers;
mod interval_timers;
mod linking_memory_map;
mod memory_streams;
mod memory_strings;
mod modern_io;
mod posix_spawn;
mod posix_timers;
mod process_control;
mod process_time;
mod random_search;
mod stdio_extensions;
mod stdio_extra;
mod stdio_header;
mod stdio_streams;
mod storage_fallback;
mod storage_paths;
mod strings_extra;
mod system_properties;
mod system_tables;
mod sysv_ipc;
mod time_calendar;
mod wide_locale;
mod wide_stdio_errors;
mod wide_strings;

pub(super) use ashmem::ashmem_ioctl;
pub(super) use environment::write_guest_environ_slot;
pub(super) use events_termios::terminal_ioctl;
pub(super) use getopt::GetoptState;
pub(super) use gnu_helpers::register_malloc_hook_slot;
pub(super) use linking_memory_map::{
    advise_guest_memory, map_guest_memory, protect_guest_memory, remap_guest_memory, unmap_guest_memory,
};
pub(super) use posix_timers::record_timer_delivery;
pub(super) use stdio_streams::write_to_file;
#[cfg(target_os = "android")]
pub(crate) use storage_paths::set_external_data_directory;
pub(super) use time_calendar::sync_timezone_globals;

use crate::engine::runtime::{self, mem, shared, Handler, Ret, Uc};

pub fn handler(name: &str) -> Option<Handler> {
    memory_strings::handler(name)
        .or_else(|| strings_extra::handler(name))
        .or_else(|| characters_format::handler(name))
        .or_else(|| wide_strings::handler(name))
        .or_else(|| wide_locale::handler(name))
        .or_else(|| stdio_streams::handler(name))
        .or_else(|| stdio_extensions::handler(name))
        .or_else(|| memory_streams::handler(name))
        .or_else(|| stdio_extra::handler(name))
        .or_else(|| fortify_checks::handler(name))
        .or_else(|| gnu_helpers::handler(name))
        .or_else(|| wide_stdio_errors::handler(name))
        .or_else(|| files_directories::handler(name))
        .or_else(|| filesystem_extra::handler(name))
        .or_else(|| filesystem_control::handler(name))
        .or_else(|| event_waits::handler(name))
        .or_else(|| events_termios::handler(name))
        .or_else(|| directory_walk::handler(name))
        .or_else(|| process_time::handler(name))
        .or_else(|| time_calendar::handler(name))
        .or_else(|| posix_timers::handler(name))
        .or_else(|| environment::handler(name))
        .or_else(|| process_control::handler(name))
        .or_else(|| random_search::handler(name))
        .or_else(|| getopt::handler(name))
        .or_else(|| system_properties::handler(name))
        .or_else(|| system_tables::handler(name))
        .or_else(|| api28_io_system::handler(name))
        .or_else(|| api28_files_tty::handler(name))
        .or_else(|| api28_tables::handler(name))
        .or_else(|| api28_search_glob::handler(name))
        .or_else(|| api28_iconv_catalog::handler(name))
        .or_else(|| modern_io::handler(name))
        .or_else(|| posix_spawn::handler(name))
        .or_else(|| sysv_ipc::handler(name))
        .or_else(|| linking_memory_map::handler(name))
}

pub(super) fn host_text(guest: u32) -> *mut libc::c_char {
    mem().host_or_null(guest) as *mut libc::c_char
}

pub(super) fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Copies the host errno into the guest's errno slot (in the guest's numbering).
pub(super) fn sync_errno(uc: &Uc) {
    let slot = uc.get_data().errno_slot;
    mem().write_u32(slot, runtime::guest_errno(last_errno()) as u32);
}

pub(super) fn set_errno(uc: &Uc, value: i32) {
    let slot = uc.get_data().errno_slot;
    mem().write_u32(slot, runtime::guest_errno(value) as u32);
}

pub(super) fn set_host_errno(value: i32) {
    #[cfg(target_os = "android")]
    unsafe {
        *libc::__errno() = value;
    }
    #[cfg(not(target_os = "android"))]
    unsafe {
        *libc::__errno_location() = value;
    }
}

pub(super) fn clear_errno() {
    set_host_errno(0);
}

/// Result of a host call that returns -1 and sets errno on failure.
pub(super) fn checked(uc: &Uc, result: i64) -> Ret {
    if result < 0 {
        sync_errno(uc);
    }
    Ret::U32(result as i32 as u32)
}

/// Captures errno before the guest lock is reacquired and pending signals run.
pub(super) fn blocking(uc: &Uc, call: impl FnOnce() -> i64) -> Ret {
    let (result, error) = runtime::without_gil(|| (call(), last_errno()));
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as u32)
}

pub(super) fn failed(uc: &Uc, error: i32) -> Ret {
    set_errno(uc, error);
    Ret::U32(u32::MAX)
}

/// Guest pointer for a host pointer that points into guest memory.
pub(super) fn back(host: *const libc::c_char) -> Ret {
    Ret::U32(mem().guest(host as *const u8))
}

pub(super) fn guest_string_in_heap(text: &[u8]) -> u32 {
    runtime::heap().strdup(text)
}

/// A shared 1 KiB scratch copy for host results like strerror().
pub(super) fn static_text(text: &[u8]) -> u32 {
    if shared().state.static_text == 0 {
        let area = shared().misc_alloc(1024, 8);
        shared().state.static_text = area;
    }
    let area = shared().state.static_text;
    let length = text.len().min(1023);
    mem().write_bytes(area, &text[..length]);
    mem().write_u8(area + length as u32, 0);
    area
}

/// A guest wchar_t string (4-byte characters), without its end mark.
/// Characters that aren't valid become U+FFFD.
pub(super) fn guest_wide_text(guest: u32) -> Vec<char> {
    let mut text = Vec::new();
    loop {
        let code = mem().read_u32(guest + text.len() as u32 * 4);
        if code == 0 {
            return text;
        }
        text.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
    }
}

/// Writes `text` and an end mark as a guest wchar_t string.
pub(super) fn write_wide_text(guest: u32, text: &[char]) {
    for (i, &character) in text.iter().enumerate() {
        mem().write_u32(guest + i as u32 * 4, character as u32);
    }
    mem().write_u32(guest + text.len() as u32 * 4, 0);
}

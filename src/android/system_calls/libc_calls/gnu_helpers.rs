//! GNU string/error helpers, C++11 thread-local atexit, and allocator tuning calls.
//!
//! Used by `super::handler`, `super::memory_strings`, and `super::super::data_import` for
//! `__gnu_basename`, `__gnu_strerror_r`, `__cxa_thread_atexit_impl`, `__register_atfork`,
//! `error`, `error_at_line`, `aligned_alloc`, `malloc_info`, `mallopt`, and malloc hooks.
//!
//! Uses `super::super` (`data_import`, `printf`, `threads`), `super::stdio_streams`,
//! `super::memory_streams`, `super::process_control`, and `crate::engine::runtime`.
//!
//! Main parts, in order: malloc hook slot registry, `error_at_line` deduplication state,
//! `handler` dispatch, hook dispatch helpers, and error-formatting helpers.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use super::super::{data_import, printf, threads};
use super::process_control::run_exit_callbacks;
use super::stdio_streams::write_to_file;
use super::{set_errno, static_text};
use crate::engine::runtime::{self, call_guest, mem, ArgSource, GuestCpu, Handler, Ret, Uc};
use crate::handler;

static MALLOC_HOOKS_IMPORTED: AtomicBool = AtomicBool::new(false);
static MALLOC_HOOK_SLOT: AtomicU32 = AtomicU32::new(0);
static MALLOC_HOOK_DEFAULT: AtomicU32 = AtomicU32::new(0);
static REALLOC_HOOK_SLOT: AtomicU32 = AtomicU32::new(0);
static REALLOC_HOOK_DEFAULT: AtomicU32 = AtomicU32::new(0);
static FREE_HOOK_SLOT: AtomicU32 = AtomicU32::new(0);
static FREE_HOOK_DEFAULT: AtomicU32 = AtomicU32::new(0);
static MEMALIGN_HOOK_SLOT: AtomicU32 = AtomicU32::new(0);
static MEMALIGN_HOOK_DEFAULT: AtomicU32 = AtomicU32::new(0);

static LAST_ERROR_LOCATION: Mutex<Option<(String, u32)>> = Mutex::new(None);

/// Records the guest slot and default stub address of a `__*_hook` data import.
pub(in crate::android::system_calls) fn register_malloc_hook_slot(name: &str, slot: u32, default_stub: u32) {
    match name {
        "__malloc_hook" => {
            MALLOC_HOOK_SLOT.store(slot, Ordering::Release);
            MALLOC_HOOK_DEFAULT.store(default_stub, Ordering::Release);
        }
        "__realloc_hook" => {
            REALLOC_HOOK_SLOT.store(slot, Ordering::Release);
            REALLOC_HOOK_DEFAULT.store(default_stub, Ordering::Release);
        }
        "__free_hook" => {
            FREE_HOOK_SLOT.store(slot, Ordering::Release);
            FREE_HOOK_DEFAULT.store(default_stub, Ordering::Release);
        }
        "__memalign_hook" => {
            MEMALIGN_HOOK_SLOT.store(slot, Ordering::Release);
            MEMALIGN_HOOK_DEFAULT.store(default_stub, Ordering::Release);
        }
        _ => return,
    }
    MALLOC_HOOKS_IMPORTED.store(true, Ordering::Release);
}

/// Returns the guest override function pointer if `__malloc_hook` was replaced by the guest.
pub(super) fn custom_malloc_hook() -> Option<u32> {
    active_custom_hook(&MALLOC_HOOK_SLOT, &MALLOC_HOOK_DEFAULT)
}

/// Returns the guest override function pointer if `__realloc_hook` was replaced by the guest.
pub(super) fn custom_realloc_hook() -> Option<u32> {
    active_custom_hook(&REALLOC_HOOK_SLOT, &REALLOC_HOOK_DEFAULT)
}

/// Returns the guest override function pointer if `__free_hook` was replaced by the guest.
pub(super) fn custom_free_hook() -> Option<u32> {
    active_custom_hook(&FREE_HOOK_SLOT, &FREE_HOOK_DEFAULT)
}

/// Returns the guest override function pointer if `__memalign_hook` was replaced by the guest.
pub(super) fn custom_memalign_hook() -> Option<u32> {
    active_custom_hook(&MEMALIGN_HOOK_SLOT, &MEMALIGN_HOOK_DEFAULT)
}

/// Dispatches GNU/Bionic extension helpers, thread-local exit hooks, and allocator controls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__gnu_basename" => handler!(|uc, args| {
            let path = args.u32();
            if path == 0 {
                return Ret::U32(0);
            }
            let memory = mem();
            let bytes = memory.null_terminated(path).to_bytes();
            let offset = bytes
                .iter()
                .rposition(|&byte| byte == b'/')
                .map_or(0, |index| index + 1);
            Ret::U32(path + offset as u32)
        }),
        "__gnu_strerror_r" => handler!(|uc, args| {
            let (error_number, buffer, length) = (args.i32(), args.u32(), args.u32());
            let bytes = error_description(error_number);
            if buffer != 0 && length > 0 {
                let copy = bytes.len().min(length as usize - 1);
                mem().write_bytes(buffer, &bytes[..copy]);
                mem().write_u8(buffer + copy as u32, 0);
                return Ret::U32(buffer);
            }
            Ret::U32(static_text(&bytes))
        }),
        "__cxa_thread_atexit_impl" => handler!(|uc, args| {
            let (destructor, argument, _dso_handle) = (args.u32(), args.u32(), args.u32());
            threads::register_thread_atexit(uc, destructor, argument);
            Ret::U32(0)
        }),
        "__register_atfork" => handler!(|uc, args| {
            let (prepare, parent, child, _dso_handle) = (args.u32(), args.u32(), args.u32(), args.u32());
            threads::register_atfork(prepare, parent, child);
            Ret::U32(0)
        }),
        "error" => handler!(|uc, args| {
            let (status, error_number, format) = (args.i32(), args.i32(), args.u32());
            emit_gnu_error(uc, status, error_number, None, format, args);
            Ret::Void
        }),
        "error_at_line" => handler!(|uc, args| {
            let (status, error_number, filename, line_number, format) =
                (args.i32(), args.i32(), args.u32(), args.u32(), args.u32());
            emit_gnu_error(uc, status, error_number, Some((filename, line_number)), format, args);
            Ret::Void
        }),
        "aligned_alloc" => handler!(|uc, args| {
            let (alignment, size) = (args.u32(), args.u32());
            if alignment == 0 || !alignment.is_power_of_two() {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            }
            let pointer = runtime::heap().memalign(alignment, size);
            if pointer == 0 && size > 0 {
                set_errno(uc, libc::ENOMEM);
            }
            Ret::U32(pointer)
        }),
        "malloc_info" => handler!(|uc, args| {
            let (options, file) = (args.i32(), args.u32());
            if options != 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let arena = runtime::heap().arena_size();
            let xml = format!(
                "<malloc version=\"jemalloc-1\">\n<heap nr=\"0\"><allocated-large>{arena}</allocated-large></heap>\n</malloc>\n"
            );
            let wrote = write_to_file(file, xml.as_bytes());
            if wrote != xml.len() {
                set_errno(uc, libc::EIO);
                return Ret::U32(u32::MAX);
            }
            Ret::U32(0)
        }),
        "mallopt" => handler!(|uc, args| {
            let (_option, _value) = (args.i32(), args.i32());
            Ret::U32(1)
        }),
        _ => None,
    }
}

fn active_custom_hook(slot_atomic: &AtomicU32, default_atomic: &AtomicU32) -> Option<u32> {
    if !MALLOC_HOOKS_IMPORTED.load(Ordering::Acquire) {
        return None;
    }
    let slot = slot_atomic.load(Ordering::Acquire);
    if slot == 0 {
        return None;
    }
    let current = mem().read_u32(slot);
    let default_stub = default_atomic.load(Ordering::Acquire);
    (current != 0 && current != default_stub).then_some(current)
}

fn error_description(error_number: i32) -> Vec<u8> {
    let text = std::io::Error::from_raw_os_error(error_number).to_string();
    let trimmed = text.split(" (os error").next().unwrap_or("").trim();
    if trimmed.is_empty() {
        format!("Unknown error {error_number}").into_bytes()
    } else {
        trimmed.as_bytes().to_vec()
    }
}

fn emit_gnu_error(
    uc: &mut Uc,
    status: i32,
    error_number: i32,
    location: Option<(u32, u32)>,
    format: u32,
    args: &mut dyn ArgSource,
) {
    let memory = mem();
    if let Some((filename_address, line_number)) = location {
        let one_per_line = memory.read_u32(data_import("error_one_per_line"));
        if one_per_line != 0 {
            let filename = if filename_address != 0 {
                memory.string(filename_address)
            } else {
                String::new()
            };
            let mut last = LAST_ERROR_LOCATION.lock().unwrap_or_else(|poison| poison.into_inner());
            if last.as_ref().is_some_and(|(previous_file, previous_line)| {
                *previous_file == filename && *previous_line == line_number
            }) {
                return;
            }
            *last = Some((filename, line_number));
        }
    }

    unsafe { libc::fflush(std::ptr::null_mut()) };
    let _ = super::memory_streams::sync_all_memory_streams();
    let count_slot = data_import("error_message_count");
    let next_count = memory.read_u32(count_slot).wrapping_add(1);
    memory.write_u32(count_slot, next_count);

    let stderr_handle = memory.read_u32(data_import("stderr"));
    let custom_printer = memory.read_u32(data_import("error_print_progname"));
    let mut output = Vec::new();
    if custom_printer != 0 {
        let _ = call_guest(uc, custom_printer, &[]);
        if location.is_none() {
            output.push(b' ');
        }
    } else {
        let program_pointer = memory.read_u32(data_import("__progname"));
        let program = if program_pointer != 0 {
            memory.string(program_pointer)
        } else {
            String::from("arm32-bridge")
        };
        output.extend_from_slice(program.as_bytes());
        output.extend_from_slice(if location.is_some() { b":" } else { b": " });
    }

    if let Some((filename_address, line_number)) = location {
        if filename_address != 0 {
            let filename = memory.string(filename_address);
            output.extend_from_slice(format!("{filename}:{line_number}: ").as_bytes());
        } else {
            output.push(b' ');
        }
    }

    if format != 0 {
        output.extend_from_slice(&printf::format(memory, format, args));
    }
    if error_number != 0 {
        output.extend_from_slice(b": ");
        output.extend_from_slice(&error_description(error_number));
    }
    output.push(b'\n');
    let _ = write_to_file(stderr_handle, &output);

    if status != 0 {
        run_exit_callbacks(uc);
        uc.get_data_mut().exit_code = Some(status);
        uc.stop();
    }
}

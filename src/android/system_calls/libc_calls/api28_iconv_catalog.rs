//! Android API 28 `iconv` character-set conversion and `<nl_types.h>` message catalog handlers.
//!
//! Used by `super::handler` to dispatch `iconv_open`, `iconv`, `iconv_close`, `catopen`,
//! `catgets`, and `catclose`. Uses `super::{failed, host_text, set_errno, sync_errno}` and
//! `crate::engine::runtime`.
//!
//! Maps host 64-bit `iconv_t` and `nl_catd` descriptors into 32-bit guest handle tables so
//! 32-bit callers can pass opaque handles across calls without pointer truncation.
//!
//! Main parts, in order: handle registries and host FFI, `handler` dispatch, and `handle_iconv`.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{failed, guest_string_in_heap, host_text, set_errno, sync_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{heap, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

struct OpenCatalog {
    host: usize,
    cached_strings: HashMap<(i32, i32), u32>,
}

static NEXT_DESCRIPTOR_HANDLE: AtomicU32 = AtomicU32::new(1);

fn iconv_handles() -> &'static Mutex<HashMap<u32, usize>> {
    static HANDLES: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn catalog_handles() -> &'static Mutex<HashMap<u32, OpenCatalog>> {
    static HANDLES: OnceLock<Mutex<HashMap<u32, OpenCatalog>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

extern "C" {
    fn iconv_open(to_code: *const c_char, from_code: *const c_char) -> *mut c_void;
    fn iconv(
        descriptor: *mut c_void,
        input_pointer: *mut *mut c_char,
        input_left: *mut usize,
        output_pointer: *mut *mut c_char,
        output_left: *mut usize,
    ) -> usize;
    fn iconv_close(descriptor: *mut c_void) -> c_int;
    fn catopen(name: *const c_char, flag: c_int) -> *mut c_void;
    fn catgets(catalog: *mut c_void, set_id: c_int, message_id: c_int, fallback: *const c_char) -> *mut c_char;
    fn catclose(catalog: *mut c_void) -> c_int;
}

/// Dispatches `iconv_open`/`iconv`/`iconv_close` and `catopen`/`catgets`/`catclose`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "iconv_open" => handler!(|uc, args| {
            let (to_code, from_code) = (args.u32(), args.u32());
            if to_code == 0 || from_code == 0 {
                return failed(uc, libc::EINVAL);
            }
            let descriptor = unsafe { iconv_open(host_text(to_code), host_text(from_code)) };
            if descriptor == usize::MAX as *mut c_void {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            let handle = NEXT_DESCRIPTOR_HANDLE.fetch_add(1, Ordering::Relaxed);
            iconv_handles()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(handle, descriptor as usize);
            Ret::U32(handle)
        }),
        "iconv" => handler!(|uc, args| {
            let (handle, input_slot, input_left_slot, output_slot, output_left_slot) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_iconv(uc, handle, input_slot, input_left_slot, output_slot, output_left_slot)
        }),
        "iconv_close" => handler!(|uc, args| {
            let handle = args.u32();
            let removed = iconv_handles()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(raw) = removed else {
                return failed(uc, libc::EBADF);
            };
            let status = unsafe { iconv_close(raw as *mut c_void) };
            if status != 0 {
                sync_errno(uc);
            }
            Ret::U32(status as u32)
        }),
        "catopen" => handler!(|uc, args| {
            let (name, flag) = (args.u32(), args.i32());
            if name == 0 {
                return failed(uc, libc::EINVAL);
            }
            let catalog = unsafe { catopen(host_text(name), flag) };
            if catalog == usize::MAX as *mut c_void {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            let handle = NEXT_DESCRIPTOR_HANDLE.fetch_add(1, Ordering::Relaxed);
            catalog_handles()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(
                    handle,
                    OpenCatalog {
                        host: catalog as usize,
                        cached_strings: HashMap::new(),
                    },
                );
            Ret::U32(handle)
        }),
        "catgets" => handler!(|uc, args| {
            let (handle, set_id, message_id, fallback) = (args.u32(), args.i32(), args.i32(), args.u32());
            let mut handles = catalog_handles().lock().unwrap_or_else(|poison| poison.into_inner());
            let Some(entry) = handles.get_mut(&handle) else {
                set_errno(uc, libc::EBADF);
                return Ret::U32(fallback);
            };
            if let Some(&cached) = entry.cached_strings.get(&(set_id, message_id)) {
                return Ret::U32(cached);
            }
            let host_fallback = host_text(fallback);
            let result = unsafe { catgets(entry.host as *mut c_void, set_id, message_id, host_fallback) };
            if result.is_null() || std::ptr::eq(result, host_fallback) {
                return Ret::U32(fallback);
            }
            let bytes = unsafe { std::ffi::CStr::from_ptr(result) }.to_bytes();
            let guest_copy = guest_string_in_heap(bytes);
            if guest_copy == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(fallback);
            }
            entry.cached_strings.insert((set_id, message_id), guest_copy);
            Ret::U32(guest_copy)
        }),
        "catclose" => handler!(|uc, args| {
            let handle = args.u32();
            let removed = catalog_handles()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(entry) = removed else {
                return failed(uc, libc::EBADF);
            };
            for (_, address) in entry.cached_strings {
                heap().free(address);
            }
            let status = unsafe { catclose(entry.host as *mut c_void) };
            if status != 0 {
                sync_errno(uc);
            }
            Ret::U32(status as u32)
        }),
        _ => None,
    }
}

fn handle_iconv(
    uc: &Uc,
    handle: u32,
    input_slot: u32,
    input_left_slot: u32,
    output_slot: u32,
    output_left_slot: u32,
) -> Ret {
    let raw = iconv_handles()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .copied();
    let Some(descriptor) = raw else {
        return failed(uc, libc::EBADF);
    };
    let memory_layout = layout();
    for slot in [input_slot, input_left_slot, output_slot, output_left_slot] {
        if slot != 0 && !memory_layout.mapped(slot, u64::from(slot) + 4) {
            return failed(uc, libc::EFAULT);
        }
    }
    let memory = mem();
    let mut input_guest = if input_slot != 0 {
        memory.read_u32(input_slot)
    } else {
        0
    };
    let mut input_left = if input_left_slot != 0 {
        memory.read_u32(input_left_slot) as usize
    } else {
        0
    };
    let mut output_guest = if output_slot != 0 {
        memory.read_u32(output_slot)
    } else {
        0
    };
    let mut output_left = if output_left_slot != 0 {
        memory.read_u32(output_left_slot) as usize
    } else {
        0
    };
    if input_guest != 0
        && input_left > 0
        && !memory_layout.mapped(input_guest, u64::from(input_guest) + input_left as u64)
    {
        return failed(uc, libc::EFAULT);
    }
    if output_guest != 0
        && output_left > 0
        && !memory_layout.mapped(output_guest, u64::from(output_guest) + output_left as u64)
    {
        return failed(uc, libc::EFAULT);
    }
    let mut host_input = if input_guest != 0 {
        memory.host(input_guest).cast::<c_char>()
    } else {
        std::ptr::null_mut()
    };
    let mut host_output = if output_guest != 0 {
        memory.host(output_guest).cast::<c_char>()
    } else {
        std::ptr::null_mut()
    };
    let input_start = host_input as usize;
    let output_start = host_output as usize;
    let count = unsafe {
        iconv(
            descriptor as *mut c_void,
            if input_slot != 0 && input_guest != 0 {
                &mut host_input
            } else {
                std::ptr::null_mut()
            },
            if input_left_slot != 0 {
                &mut input_left
            } else {
                std::ptr::null_mut()
            },
            if output_slot != 0 && output_guest != 0 {
                &mut host_output
            } else {
                std::ptr::null_mut()
            },
            if output_left_slot != 0 {
                &mut output_left
            } else {
                std::ptr::null_mut()
            },
        )
    };
    if input_slot != 0 && input_guest != 0 {
        input_guest = input_guest.wrapping_add((host_input as usize).saturating_sub(input_start) as u32);
        memory.write_u32(input_slot, input_guest);
    }
    if input_left_slot != 0 {
        memory.write_u32(input_left_slot, input_left as u32);
    }
    if output_slot != 0 && output_guest != 0 {
        output_guest = output_guest.wrapping_add((host_output as usize).saturating_sub(output_start) as u32);
        memory.write_u32(output_slot, output_guest);
    }
    if output_left_slot != 0 {
        memory.write_u32(output_left_slot, output_left as u32);
    }
    if count == usize::MAX {
        sync_errno(uc);
        return Ret::U32(u32::MAX);
    }
    Ret::U32(count as u32)
}

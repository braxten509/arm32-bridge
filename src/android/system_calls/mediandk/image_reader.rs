//! Android `AImageReader_*` bridge for 32-bit games (all 14 API 24–28 reader functions).
//!
//! Used by `super::handler`. Uses `super::{host, image}`, `super::super::egl` (for
//! `ANativeWindow*` and `AHardwareBuffer*` handles), and `crate::engine::{log, runtime}`.
//!
//! Wraps host `AImageReader*` pointers in opaque 32-bit handles with single-delete teardown,
//! coordinates plane-copy safety with child `AImage` handles, and routes listener callbacks
//! through stable token registries so replaced listeners never free queued callback contexts.
//!
//! Main parts, in order: listener registries and `ImageReaderEntry` table, `handler` dispatch,
//! reader lifecycle and image acquisition helpers, and listener registration/trampolines.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::super::egl;
use super::host::{
    mapped_range, next_handle, resolve_symbol, AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use super::image::{clear_reader_plane_copies, insert_image};
use crate::engine::log;
use crate::engine::runtime::{self, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

#[repr(C)]
struct HostImageListener {
    context: *mut c_void,
    on_image_available: Option<extern "C" fn(*mut c_void, *mut c_void)>,
}

#[repr(C)]
struct HostBufferRemovedListener {
    context: *mut c_void,
    on_buffer_removed: Option<extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>,
}

struct ImageListenerState {
    active: AtomicBool,
    guest_reader: u32,
    guest_context: u32,
    guest_callback: u32,
}

struct BufferRemovedListenerState {
    active: AtomicBool,
    guest_reader: u32,
    guest_context: u32,
    guest_callback: u32,
}

struct ImageReaderEntry {
    host: usize,
    closing: Arc<AtomicBool>,
    operation_lock: Mutex<()>,
    plane_copy_lock: Arc<Mutex<()>>,
    image_tokens: Mutex<Vec<usize>>,
    buffer_tokens: Mutex<Vec<usize>>,
}

static NEXT_LISTENER_TOKEN: AtomicUsize = AtomicUsize::new(1);

fn next_listener_token() -> usize {
    NEXT_LISTENER_TOKEN.fetch_add(1, Ordering::Relaxed)
}

fn image_listeners() -> &'static Mutex<HashMap<usize, Arc<ImageListenerState>>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, Arc<ImageListenerState>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn buffer_listeners() -> &'static Mutex<HashMap<usize, Arc<BufferRemovedListenerState>>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, Arc<BufferRemovedListenerState>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn readers() -> &'static Mutex<HashMap<u32, Arc<ImageReaderEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<ImageReaderEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_reader(handle: u32) -> Option<Arc<ImageReaderEntry>> {
    readers()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .filter(|entry| !entry.closing.load(Ordering::Acquire))
        .map(Arc::clone)
}

/// Dispatches all 14 Android API 28 `AImageReader_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AImageReader_new" => handler!(|uc, args| {
            let (width, height, format, max_images, reader_out) =
                (args.i32(), args.i32(), args.i32(), args.i32(), args.u32());
            if !mapped_range(reader_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImageReader_new") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(i32, i32, i32, i32, *mut *mut c_void) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            let (status, host_reader) = without_gil(move || {
                let mut reader: *mut c_void = std::ptr::null_mut();
                let status = call(width, height, format, max_images, &mut reader);
                (status, reader as usize)
            });
            if status == AMEDIA_OK && host_reader != 0 {
                mem().write_u32(reader_out, insert_reader(host_reader));
            }
            Ret::U32(status as u32)
        }),
        "AImageReader_newWithUsage" => handler!(|uc, args| {
            let (width, height, format, usage, max_images, reader_out) =
                (args.i32(), args.i32(), args.i32(), args.u64(), args.i32(), args.u32());
            if !mapped_range(reader_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImageReader_newWithUsage") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(i32, i32, i32, u64, i32, *mut *mut c_void) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            let (status, host_reader) = without_gil(move || {
                let mut reader: *mut c_void = std::ptr::null_mut();
                let status = call(width, height, format, usage, max_images, &mut reader);
                (status, reader as usize)
            });
            if status == AMEDIA_OK && host_reader != 0 {
                mem().write_u32(reader_out, insert_reader(host_reader));
            }
            Ret::U32(status as u32)
        }),
        "AImageReader_delete" => handler!(|uc, args| {
            delete_reader(args.u32());
            Ret::Void
        }),
        "AImageReader_getWindow" => handler!(|uc, args| {
            let (handle, window_out) = (args.u32(), args.u32());
            let Some(entry) = lookup_reader(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            if !mapped_range(window_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AImageReader_getWindow") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void, *mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let mut host_window: *mut c_void = std::ptr::null_mut();
            let status = call(entry.host as *mut c_void, &mut host_window);
            if status == AMEDIA_OK {
                mem().write_u32(window_out, egl::handle_for(host_window));
            }
            Ret::U32(status as u32)
        }),
        "AImageReader_getWidth" | "AImageReader_getHeight" | "AImageReader_getFormat" | "AImageReader_getMaxImages" => {
            handler!(|uc, args| {
                let (handle, value_out) = (args.u32(), args.u32());
                let Some(entry) = lookup_reader(handle) else {
                    return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
                };
                if !mapped_range(value_out, 4) {
                    return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
                }
                let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                    return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
                };
                let call: extern "C" fn(*mut c_void, *mut i32) -> i32 = unsafe { std::mem::transmute(symbol) };
                let mut value = 0i32;
                let status = call(entry.host as *mut c_void, &mut value);
                if status == AMEDIA_OK {
                    mem().write_u32(value_out, value as u32);
                }
                Ret::U32(status as u32)
            })
        }
        "AImageReader_acquireNextImage" | "AImageReader_acquireLatestImage" => handler!(|uc, args| {
            let (handle, image_out) = (args.u32(), args.u32());
            Ret::U32(acquire_image(uc.get_data().current_call, handle, image_out, None) as u32)
        }),
        "AImageReader_acquireNextImageAsync" | "AImageReader_acquireLatestImageAsync" => handler!(|uc, args| {
            let (handle, image_out, fence_out) = (args.u32(), args.u32(), args.u32());
            Ret::U32(acquire_image(uc.get_data().current_call, handle, image_out, Some(fence_out)) as u32)
        }),
        "AImageReader_setImageListener" => {
            handler!(|uc, args| { Ret::U32(set_image_listener(args.u32(), args.u32()) as u32) })
        }
        "AImageReader_setBufferRemovedListener" => {
            handler!(|uc, args| { Ret::U32(set_buffer_removed_listener(args.u32(), args.u32()) as u32) })
        }
        _ => None,
    }
}

fn insert_reader(host: usize) -> u32 {
    let handle = next_handle();
    readers().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        handle,
        Arc::new(ImageReaderEntry {
            host,
            closing: Arc::new(AtomicBool::new(false)),
            operation_lock: Mutex::new(()),
            plane_copy_lock: Arc::new(Mutex::new(())),
            image_tokens: Mutex::new(Vec::new()),
            buffer_tokens: Mutex::new(Vec::new()),
        }),
    );
    handle
}

fn delete_reader(handle: u32) {
    if handle == 0 {
        return;
    }
    let removed = readers()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&handle);
    let Some(entry) = removed else {
        return;
    };
    // Mark closing first so in-flight plane getters exit immediately without blocking on plane_copy_lock.
    if entry.closing.swap(true, Ordering::AcqRel) {
        return;
    }
    let entry_for_delete = Arc::clone(&entry);
    if let Some(symbol) = resolve_symbol("AImageReader_delete") {
        let call: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(symbol) };
        without_gil(move || {
            let _serial = entry_for_delete
                .operation_lock
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let _planes = entry_for_delete
                .plane_copy_lock
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            call(entry_for_delete.host as *mut c_void);
        });
    }
    // Retire all listener tokens only after host AImageReader_delete has drained its listener thread.
    let retired_image: Vec<usize> = entry
        .image_tokens
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .drain(..)
        .collect();
    if !retired_image.is_empty() {
        let mut table = image_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
        for token in retired_image {
            table.remove(&token);
        }
    }
    let retired_buffer: Vec<usize> = entry
        .buffer_tokens
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .drain(..)
        .collect();
    if !retired_buffer.is_empty() {
        let mut table = buffer_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
        for token in retired_buffer {
            table.remove(&token);
        }
    }
    clear_reader_plane_copies(handle);
}

fn acquire_image(symbol_name: &str, reader_handle: u32, image_out: u32, fence_out: Option<u32>) -> i32 {
    let Some(entry) = lookup_reader(reader_handle) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if !mapped_range(image_out, 4) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    if let Some(fence_address) = fence_out {
        if !mapped_range(fence_address, 4) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
    }
    let Some(symbol) = resolve_symbol(symbol_name) else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let host_reader = entry.host;
    let (status, host_image, fence_descriptor) = match fence_out {
        None => {
            let call: extern "C" fn(*mut c_void, *mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            without_gil(move || {
                let mut image: *mut c_void = std::ptr::null_mut();
                let status = call(host_reader as *mut c_void, &mut image);
                (status, image as usize, -1)
            })
        }
        Some(_) => {
            let call: extern "C" fn(*mut c_void, *mut *mut c_void, *mut i32) -> i32 =
                unsafe { std::mem::transmute(symbol) };
            without_gil(move || {
                let mut image: *mut c_void = std::ptr::null_mut();
                let mut fence = -1i32;
                let status = call(host_reader as *mut c_void, &mut image, &mut fence);
                (status, image as usize, fence)
            })
        }
    };
    if status == AMEDIA_OK && host_image != 0 {
        let image_handle = insert_image(
            host_image,
            reader_handle,
            Arc::clone(&entry.closing),
            Arc::clone(&entry.plane_copy_lock),
        );
        let memory = mem();
        memory.write_u32(image_out, image_handle);
        if let Some(fence_address) = fence_out {
            memory.write_u32(fence_address, fence_descriptor as u32);
        }
    }
    status
}

extern "C" fn image_available_trampoline(raw_token: *mut c_void, _host_reader: *mut c_void) {
    let token = raw_token as usize;
    if token == 0 {
        return;
    }
    let state = image_listeners()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&token)
        .map(Arc::clone);
    let Some(state) = state else {
        return;
    };
    if !state.active.load(Ordering::Acquire) || state.guest_callback == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(uc, state.guest_callback, &[state.guest_context, state.guest_reader]) {
        log::line(&format!("[bridge] AImageReader onImageAvailable failed: {error}"));
    }
}

extern "C" fn buffer_removed_trampoline(raw_token: *mut c_void, _host_reader: *mut c_void, host_buffer: *mut c_void) {
    let token = raw_token as usize;
    if token == 0 {
        return;
    }
    let state = buffer_listeners()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&token)
        .map(Arc::clone);
    let Some(state) = state else {
        return;
    };
    if !state.active.load(Ordering::Acquire) || state.guest_callback == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let guest_buffer = egl::handle_for(host_buffer);
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        state.guest_callback,
        &[state.guest_context, state.guest_reader, guest_buffer],
    ) {
        log::line(&format!("[bridge] AImageReader onBufferRemoved failed: {error}"));
    }
}

fn set_image_listener(reader_handle: u32, listener_address: u32) -> i32 {
    let Some(entry) = lookup_reader(reader_handle) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    let Some(symbol) = resolve_symbol("AImageReader_setImageListener") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let new_registration = if listener_address == 0 {
        None
    } else {
        if !mapped_range(listener_address, 8) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        let memory = mem();
        let guest_context = memory.read_u32(listener_address);
        let guest_callback = memory.read_u32(listener_address + 4);
        (guest_callback != 0).then(|| {
            let token = next_listener_token();
            let state = Arc::new(ImageListenerState {
                active: AtomicBool::new(true),
                guest_reader: reader_handle,
                guest_context,
                guest_callback,
            });
            (token, state)
        })
    };
    let call: extern "C" fn(*mut c_void, *mut HostImageListener) -> i32 = unsafe { std::mem::transmute(symbol) };
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        let token = if let Some((token, state)) = new_registration {
            image_listeners()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(token, state);
            token
        } else {
            0
        };
        let status = if token == 0 {
            call(entry.host as *mut c_void, std::ptr::null_mut())
        } else {
            let mut host_listener = HostImageListener {
                context: token as *mut c_void,
                on_image_available: Some(image_available_trampoline),
            };
            call(entry.host as *mut c_void, &mut host_listener)
        };
        if status == AMEDIA_OK {
            // Keep prior tokens allocated until reader delete so queued Android callbacks never UAF.
            let mut tokens = entry.image_tokens.lock().unwrap_or_else(|poison| poison.into_inner());
            let registry = image_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
            for &old_token in tokens.iter() {
                if let Some(old_state) = registry.get(&old_token) {
                    old_state.active.store(false, Ordering::Release);
                }
            }
            if token != 0 {
                tokens.push(token);
            }
        } else if token != 0 {
            image_listeners()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&token);
        }
        status
    })
}

fn set_buffer_removed_listener(reader_handle: u32, listener_address: u32) -> i32 {
    let Some(entry) = lookup_reader(reader_handle) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    let Some(symbol) = resolve_symbol("AImageReader_setBufferRemovedListener") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let new_registration = if listener_address == 0 {
        None
    } else {
        if !mapped_range(listener_address, 8) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        let memory = mem();
        let guest_context = memory.read_u32(listener_address);
        let guest_callback = memory.read_u32(listener_address + 4);
        (guest_callback != 0).then(|| {
            let token = next_listener_token();
            let state = Arc::new(BufferRemovedListenerState {
                active: AtomicBool::new(true),
                guest_reader: reader_handle,
                guest_context,
                guest_callback,
            });
            (token, state)
        })
    };
    let call: extern "C" fn(*mut c_void, *mut HostBufferRemovedListener) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        let token = if let Some((token, state)) = new_registration {
            buffer_listeners()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(token, state);
            token
        } else {
            0
        };
        let status = if token == 0 {
            call(entry.host as *mut c_void, std::ptr::null_mut())
        } else {
            let mut host_listener = HostBufferRemovedListener {
                context: token as *mut c_void,
                on_buffer_removed: Some(buffer_removed_trampoline),
            };
            call(entry.host as *mut c_void, &mut host_listener)
        };
        if status == AMEDIA_OK {
            let mut tokens = entry.buffer_tokens.lock().unwrap_or_else(|poison| poison.into_inner());
            let registry = buffer_listeners().lock().unwrap_or_else(|poison| poison.into_inner());
            for &old_token in tokens.iter() {
                if let Some(old_state) = registry.get(&old_token) {
                    old_state.active.store(false, Ordering::Release);
                }
            }
            if token != 0 {
                tokens.push(token);
            }
        } else if token != 0 {
            buffer_listeners()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&token);
        }
        status
    })
}

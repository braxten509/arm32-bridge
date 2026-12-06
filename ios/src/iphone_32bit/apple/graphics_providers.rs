//! Core Graphics 32-bit direct and sequential `CGDataProvider` callback bridges.
//!
//! Used by `apple::register`. Bridges `CGDataProviderCreateDirect` and
//! `CGDataProviderCreateSequential` callback tables across the 32-bit guest/host boundary.
//!
//! Uses `arm32_bridge::engine::runtime` and `super::{host_fn, object_to_guest}`.
//!
//! Main parts, in order: callback layout constants and host C structs, trampoline tables, public
//! `register`, and private guest callback trampolines.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::{host_fn, object_to_guest};

const GUEST_WORD_STRIDE: u32 = 4;

#[repr(C)]
struct HostDirectCallbacks {
    version: u32,
    get_byte_pointer: Option<extern "C" fn(usize) -> *const u8>,
    release_byte_pointer: Option<extern "C" fn(usize, *const u8)>,
    get_bytes_at_position: Option<extern "C" fn(usize, *mut u8, i64, usize) -> usize>,
    release_info: Option<extern "C" fn(usize)>,
}

#[repr(C)]
struct HostSequentialCallbacks {
    version: u32,
    get_bytes: Option<extern "C" fn(usize, *mut u8, usize) -> usize>,
    skip_forward: Option<extern "C" fn(usize, i64) -> i64>,
    rewind: Option<extern "C" fn(usize)>,
    release_info: Option<extern "C" fn(usize)>,
}

#[derive(Clone, Copy)]
struct DirectEntry {
    guest_info: u32,
    get_byte_pointer: u32,
    release_byte_pointer: u32,
    get_bytes_at_position: u32,
    release_info: u32,
}

#[derive(Clone, Copy)]
struct SequentialEntry {
    guest_info: u32,
    get_bytes: u32,
    release_info: u32,
}

static NEXT_PROVIDER_KEY: AtomicUsize = AtomicUsize::new(1);
static DIRECT_PROVIDERS: Mutex<Option<HashMap<usize, DirectEntry>>> = Mutex::new(None);
static SEQUENTIAL_PROVIDERS: Mutex<Option<HashMap<usize, SequentialEntry>>> = Mutex::new(None);

/// Registers the 2 callback-bearing 32-bit `CGDataProvider` bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "CGDataProviderCreateDirect",
        handler!(|uc, args| {
            let (guest_info, size, callbacks_addr) = (args.u32(), args.i64(), args.u32());
            type CreateFn = unsafe extern "C" fn(usize, i64, *const HostDirectCallbacks) -> usize;
            let Some(create) = host_fn!("CGDataProviderCreateDirect": CreateFn) else {
                return super::no_host_function(uc, "CGDataProviderCreateDirect");
            };
            if callbacks_addr == 0 {
                return Ret::U32(0);
            }
            let version = mem().read_u32(callbacks_addr);
            let get_byte_pointer = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE);
            let release_byte_pointer = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 2);
            let get_bytes_at_position = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 3);
            let release_info = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 4);
            let key = NEXT_PROVIDER_KEY.fetch_add(1, Ordering::Relaxed);
            DIRECT_PROVIDERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    DirectEntry {
                        guest_info,
                        get_byte_pointer,
                        release_byte_pointer,
                        get_bytes_at_position,
                        release_info,
                    },
                );
            let host_callbacks = HostDirectCallbacks {
                version,
                get_byte_pointer: (get_byte_pointer != 0)
                    .then_some(direct_get_pointer_trampoline as extern "C" fn(usize) -> *const u8),
                release_byte_pointer: (release_byte_pointer != 0)
                    .then_some(direct_release_pointer_trampoline as extern "C" fn(usize, *const u8)),
                get_bytes_at_position: (get_bytes_at_position != 0)
                    .then_some(direct_get_bytes_trampoline as extern "C" fn(usize, *mut u8, i64, usize) -> usize),
                release_info: Some(direct_release_info_trampoline),
            };
            let provider = unsafe { create(key, size, &host_callbacks) };
            if provider == 0 {
                DIRECT_PROVIDERS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(object_to_guest(provider))
        }),
    );

    function(
        "CGDataProviderCreateSequential",
        handler!(|uc, args| {
            let (guest_info, callbacks_addr) = (args.u32(), args.u32());
            type CreateFn = unsafe extern "C" fn(usize, *const HostSequentialCallbacks) -> usize;
            let Some(create) = host_fn!("CGDataProviderCreateSequential": CreateFn) else {
                return super::no_host_function(uc, "CGDataProviderCreateSequential");
            };
            if callbacks_addr == 0 {
                return Ret::U32(0);
            }
            let version = mem().read_u32(callbacks_addr);
            let get_bytes = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE);
            let release_info = mem().read_u32(callbacks_addr + GUEST_WORD_STRIDE * 4);
            let key = NEXT_PROVIDER_KEY.fetch_add(1, Ordering::Relaxed);
            SEQUENTIAL_PROVIDERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    SequentialEntry {
                        guest_info,
                        get_bytes,
                        release_info,
                    },
                );
            let host_callbacks = HostSequentialCallbacks {
                version,
                get_bytes: (get_bytes != 0)
                    .then_some(sequential_get_bytes_trampoline as extern "C" fn(usize, *mut u8, usize) -> usize),
                skip_forward: None,
                rewind: None,
                release_info: Some(sequential_release_info_trampoline),
            };
            let provider = unsafe { create(key, &host_callbacks) };
            if provider == 0 {
                SEQUENTIAL_PROVIDERS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(object_to_guest(provider))
        }),
    );
}

extern "C" fn direct_get_pointer_trampoline(key: usize) -> *const u8 {
    let entry = DIRECT_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return std::ptr::null();
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let guest_pointer = super::super::call(uc, state.get_byte_pointer, &[state.guest_info]).unwrap_or(0) as u32;
    mem().host_or_null(guest_pointer)
}

extern "C" fn direct_release_pointer_trampoline(key: usize, pointer: *const u8) {
    let entry = DIRECT_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return };
    let guest_pointer = if pointer.is_null() {
        0
    } else {
        mem().guest(pointer as *mut u8)
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let _ = super::super::call(uc, state.release_byte_pointer, &[state.guest_info, guest_pointer]);
}

extern "C" fn direct_get_bytes_trampoline(key: usize, buffer: *mut u8, position: i64, count: usize) -> usize {
    let entry = DIRECT_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return 0 };
    let _gil = runtime::hold_gil();
    let guest_buffer = runtime::heap().malloc(count as u32);
    if guest_buffer == 0 {
        return 0;
    }
    let uc = runtime::engine();
    let position_bits = position as u64;
    let read = super::super::call(
        uc,
        state.get_bytes_at_position,
        &[
            state.guest_info,
            guest_buffer,
            position_bits as u32,
            (position_bits >> 32) as u32,
            count as u32,
        ],
    )
    .unwrap_or(0) as usize;
    let clamped = read.min(count);
    if clamped > 0 {
        unsafe { std::ptr::copy_nonoverlapping(mem().host(guest_buffer), buffer, clamped) };
    }
    runtime::heap().free(guest_buffer);
    clamped
}

extern "C" fn direct_release_info_trampoline(key: usize) {
    let entry = DIRECT_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = entry else { return };
    if state.release_info != 0 {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let _ = super::super::call(uc, state.release_info, &[state.guest_info]);
    }
}

extern "C" fn sequential_get_bytes_trampoline(key: usize, buffer: *mut u8, count: usize) -> usize {
    let entry = SEQUENTIAL_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else { return 0 };
    let _gil = runtime::hold_gil();
    let guest_buffer = runtime::heap().malloc(count as u32);
    if guest_buffer == 0 {
        return 0;
    }
    let uc = runtime::engine();
    let read =
        super::super::call(uc, state.get_bytes, &[state.guest_info, guest_buffer, count as u32]).unwrap_or(0) as usize;
    let clamped = read.min(count);
    if clamped > 0 {
        unsafe { std::ptr::copy_nonoverlapping(mem().host(guest_buffer), buffer, clamped) };
    }
    runtime::heap().free(guest_buffer);
    clamped
}

extern "C" fn sequential_release_info_trampoline(key: usize) {
    let entry = SEQUENTIAL_PROVIDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(state) = entry else { return };
    if state.release_info != 0 {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let _ = super::super::call(uc, state.release_info, &[state.guest_info]);
    }
}

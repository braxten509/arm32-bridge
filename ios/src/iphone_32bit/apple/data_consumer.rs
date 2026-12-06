//! 32-bit guest callback wrapper for `CGDataConsumerCreate`.
//!
//! Used by `super::register` so 32-bit iPhone games can create callback-backed `CGDataConsumer`
//! objects (for example when passing a custom sink to `CGImageDestinationCreateWithDataConsumer`).
//! Uses `arm32_bridge::engine::runtime`, `super::{host_fn, object_to_guest}`, and `super::super`.
//!
//! Main parts, in order: callback table storage and `GuestConsumerCallbacks` struct, public
//! `register`, and host-to-guest `put_bytes_trampoline` and `release_trampoline` callbacks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use super::{host_fn, object_to_guest};

/// Host-side `CGDataConsumerCallbacks` struct passed to the 64-bit `CGDataConsumerCreate`.
#[repr(C)]
struct HostConsumerCallbacks {
    put_bytes: usize,
    release_consumer: usize,
}

#[derive(Clone, Copy)]
struct GuestConsumerCallbacks {
    info: u32,
    put_bytes: u32,
    release_consumer: u32,
}

static CONSUMERS: Mutex<Option<HashMap<usize, GuestConsumerCallbacks>>> = Mutex::new(None);
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

/// Registers the 32-bit `CGDataConsumerCreate` wrapper routing callbacks through the guest CPU.
pub fn register() {
    super::super::function("CGDataConsumerCreate", data_consumer_create);
}

fn data_consumer_create(uc: &mut Uc, args: &mut Args) -> Ret {
    let (info, callbacks_address) = (args.u32(), args.u32());
    if callbacks_address == 0 {
        return Ret::U32(0);
    }
    let put_bytes = mem().read_u32(callbacks_address);
    let release_consumer = mem().read_u32(callbacks_address + 4);
    if put_bytes == 0 {
        return Ret::U32(0);
    }
    type Create = unsafe extern "C" fn(usize, *const HostConsumerCallbacks) -> usize;
    let Some(create) = host_fn!("CGDataConsumerCreate": Create) else {
        return super::no_host_function(uc, "CGDataConsumerCreate");
    };
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    CONSUMERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            key,
            GuestConsumerCallbacks {
                info,
                put_bytes,
                release_consumer,
            },
        );
    let host_callbacks = HostConsumerCallbacks {
        put_bytes: put_bytes_trampoline as usize,
        release_consumer: release_trampoline as usize,
    };
    let consumer = unsafe { create(key, &host_callbacks) };
    if consumer == 0 {
        if let Some(table) = CONSUMERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            table.remove(&key);
        }
        return Ret::U32(0);
    }
    Ret::U32(object_to_guest(consumer))
}

extern "C" fn put_bytes_trampoline(key: usize, buffer: *const u8, count: usize) -> usize {
    if buffer.is_null() || count == 0 {
        return 0;
    }
    let entry = CONSUMERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(callbacks) = entry else {
        return 0;
    };
    let Ok(guest_count) = u32::try_from(count) else {
        return 0;
    };
    let guest_buffer = super::super::alloc(guest_count);
    if guest_buffer == 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(buffer, count) };
    mem().write_bytes(guest_buffer, slice);
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let written = match super::super::call(uc, callbacks.put_bytes, &[callbacks.info, guest_buffer, guest_count]) {
        Ok(value) => (value as u32 as usize).min(count),
        Err(error) => {
            runtime::stop_with_fault(uc, format!("CGDataConsumer putBytes callback: {error}"));
            0
        }
    };
    super::super::free(guest_buffer);
    written
}

extern "C" fn release_trampoline(key: usize) {
    let entry = CONSUMERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&key));
    let Some(callbacks) = entry else {
        return;
    };
    if callbacks.release_consumer == 0 {
        return;
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = super::super::call(uc, callbacks.release_consumer, &[callbacks.info]) {
        runtime::stop_with_fault(uc, format!("CGDataConsumer release callback: {error}"));
    }
}

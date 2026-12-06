//! AudioToolbox `AudioQueue` C bindings for 32-bit iPhone games.
//!
//! Used by `apple::register`. Translates 28-byte armv7 `AudioQueueBuffer` structs to and from
//! 56-byte host `AudioQueueBuffer` structs, routes `AudioQueueOutputCallback` and property
//! listeners through guest trampolines, and releases the guest lock on blocking transport calls.
//!
//! Uses `arm32_bridge::engine::runtime`, `super::{forget_handle, handle_to_guest, handle_to_host,
//! host_fn, host_functions, object_to_host, register_all}`, and `super::super::{alloc, call, free}`.
//!
//! Main parts, in order: 32/64-bit buffer layout constants, queue callback and buffer mirror tables,
//! public `register`, and private buffer sync and callback trampoline helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::{
    forget_handle, handle_to_guest, handle_to_host, host_fn, host_functions, object_to_host, register_all, Handle, Ptr,
    F32, I32, U32,
};

const AUDIO_PARAM_ERROR: i32 = -50;
const AUDIO_MEM_FULL_ERROR: i32 = -108;
const GUEST_BUFFER_HEADER: u32 = 28;
const PACKET_DESCRIPTION_SIZE: u32 = 16;

/// Mirror pairing one 32-bit guest `AudioQueueBuffer` block with its 64-bit host buffer.
#[derive(Clone, Copy)]
struct QueueBuffer {
    queue: usize,
    host: usize,
    guest: u32,
    guest_data: u32,
    guest_descriptions: u32,
    capacity: u32,
    description_capacity: u32,
}

static OUTPUT_CALLBACKS: Mutex<Option<HashMap<usize, (u32, u32)>>> = Mutex::new(None);
static QUEUE_CALLBACK_KEYS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
static PROPERTY_LISTENERS: Mutex<Option<HashMap<(usize, u32, u32, u32), usize>>> = Mutex::new(None);
static LISTENER_TARGETS: Mutex<Option<HashMap<usize, (u32, u32)>>> = Mutex::new(None);
static BUFFERS_BY_GUEST: Mutex<Option<HashMap<u32, QueueBuffer>>> = Mutex::new(None);
static BUFFERS_BY_HOST: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

/// Registers all 23 32-bit `AudioQueue*` C function stand-ins.
pub fn register() {
    register_all(host_functions! {
        "AudioQueueStart" => fn(queue: Handle, start_time: Ptr) -> I32;
        "AudioQueuePause" => fn(queue: Handle) -> I32;
        "AudioQueueFlush" => fn(queue: Handle) -> I32;
        "AudioQueuePrime" => fn(queue: Handle, frames: U32, prepared: Ptr) -> I32;
        "AudioQueueSetProperty" => fn(queue: Handle, property: U32, data: Ptr, size: U32) -> I32;
        "AudioQueueGetProperty" => fn(queue: Handle, property: U32, data: Ptr, size: Ptr) -> I32;
        "AudioQueueGetPropertySize" => fn(queue: Handle, property: U32, size: Ptr) -> I32;
        "AudioQueueSetParameter" => fn(queue: Handle, parameter: U32, value: F32) -> I32;
        "AudioQueueGetParameter" => fn(queue: Handle, parameter: U32, value: Ptr) -> I32;
        "AudioQueueGetCurrentTime" => fn(queue: Handle, timeline: Handle, stamp: Ptr, discontinuity: Ptr) -> I32;
        "AudioQueueSetOfflineRenderFormat" => fn(queue: Handle, format: Ptr, layout: Ptr) -> I32;
    });

    // AudioQueueNewOutput(format, callback, userData, runLoop, runLoopMode, flags, *outAQ).
    super::super::function(
        "AudioQueueNewOutput",
        handler!(|uc, args| {
            let (format, callback, user_data, run_loop, mode, flags, out) = (
                args.u32(),
                args.u32(),
                args.u32(),
                object_to_host(args.u32()),
                object_to_host(args.u32()),
                args.u32(),
                args.u32(),
            );
            type NewOutput = unsafe extern "C" fn(*const u8, usize, usize, usize, usize, u32, *mut usize) -> i32;
            let Some(new_output) = host_fn!("AudioQueueNewOutput": NewOutput) else {
                return super::no_host_function(uc, "AudioQueueNewOutput");
            };
            let (host_callback, host_user) = if callback == 0 {
                (0, 0)
            } else {
                let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
                OUTPUT_CALLBACKS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(key, (callback, user_data));
                (output_trampoline as usize, key)
            };
            let mut host_queue = 0usize;
            let status = unsafe {
                new_output(
                    mem().host_or_null(format),
                    host_callback,
                    host_user,
                    run_loop,
                    mode,
                    flags,
                    &mut host_queue,
                )
            };
            if status == 0 {
                if host_user != 0 {
                    QUEUE_CALLBACK_KEYS
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .get_or_insert_with(HashMap::new)
                        .insert(host_queue, host_user);
                }
            } else if host_user != 0 {
                if let Some(table) = OUTPUT_CALLBACKS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                {
                    table.remove(&host_user);
                }
            }
            if out != 0 {
                mem().write_u32(out, if status == 0 { handle_to_guest(host_queue) } else { 0 });
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueAllocateBuffer",
        handler!(|uc, args| {
            let (queue, size, out) = (handle_to_host(args.u32()), args.u32(), args.u32());
            allocate_guest_buffer(uc, queue, size, 0, out)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueAllocateBufferWithPacketDescriptions",
        handler!(|uc, args| {
            let (queue, size, descriptions, out) = (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            allocate_guest_buffer(uc, queue, size, descriptions, out)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueFreeBuffer",
        handler!(|uc, args| {
            let (queue, guest_buffer) = (handle_to_host(args.u32()), args.u32());
            let Some(free_buffer) = host_fn!("AudioQueueFreeBuffer": unsafe extern "C" fn(usize, usize) -> i32) else {
                return super::no_host_function(uc, "AudioQueueFreeBuffer");
            };
            let Some(buffer) = find_buffer(guest_buffer) else {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            };
            let status = unsafe { free_buffer(queue, buffer.host) };
            if status == 0 {
                if let Some(removed) = remove_buffer(guest_buffer) {
                    super::super::free(removed.guest);
                }
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueEnqueueBuffer",
        handler!(|uc, args| {
            let (queue, guest_buffer, count, descriptions) =
                (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            type Enqueue = unsafe extern "C" fn(usize, usize, u32, *const u8) -> i32;
            let Some(enqueue) = host_fn!("AudioQueueEnqueueBuffer": Enqueue) else {
                return super::no_host_function(uc, "AudioQueueEnqueueBuffer");
            };
            let Some(buffer) = sync_guest_to_host_buffer(guest_buffer) else {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            };
            let status = unsafe { enqueue(queue, buffer.host, count, mem().host_or_null(descriptions)) };
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueEnqueueBufferWithParameters",
        handler!(|uc, args| {
            let queue = handle_to_host(args.u32());
            let guest_buffer = args.u32();
            let count = args.u32();
            let descriptions = args.u32();
            let trim_start = args.u32();
            let trim_end = args.u32();
            let parameter_count = args.u32();
            let parameters = args.u32();
            let start_time = args.u32();
            let actual_start = args.u32();
            type EnqueueParams =
                unsafe extern "C" fn(usize, usize, u32, *const u8, u32, u32, u32, usize, usize, *mut u8) -> i32;
            let Some(enqueue) = host_fn!("AudioQueueEnqueueBufferWithParameters": EnqueueParams) else {
                return super::no_host_function(uc, "AudioQueueEnqueueBufferWithParameters");
            };
            let Some(buffer) = sync_guest_to_host_buffer(guest_buffer) else {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            };
            let status = unsafe {
                enqueue(
                    queue,
                    buffer.host,
                    count,
                    mem().host_or_null(descriptions),
                    trim_start,
                    trim_end,
                    parameter_count,
                    mem().host_or_null(parameters) as usize,
                    mem().host_or_null(start_time) as usize,
                    mem().host_or_null(actual_start),
                )
            };
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    // Stop, Reset, Dispose, and OfflineRender may wait for or trigger callbacks, so release GIL.
    super::super::function(
        "AudioQueueStop",
        handler!(|uc, args| {
            let (queue, immediate) = (handle_to_host(args.u32()), args.u32() as u8);
            let Some(stop) = host_fn!("AudioQueueStop": unsafe extern "C" fn(usize, u8) -> i32) else {
                return super::no_host_function(uc, "AudioQueueStop");
            };
            Ret::U32(runtime::without_gil(|| unsafe { stop(queue, immediate) }) as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueReset",
        handler!(|uc, args| {
            let queue = handle_to_host(args.u32());
            let Some(reset) = host_fn!("AudioQueueReset": unsafe extern "C" fn(usize) -> i32) else {
                return super::no_host_function(uc, "AudioQueueReset");
            };
            Ret::U32(runtime::without_gil(|| unsafe { reset(queue) }) as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueDispose",
        handler!(|uc, args| {
            let (guest_queue, immediate) = (args.u32(), args.u32() as u8);
            let Some(dispose) = host_fn!("AudioQueueDispose": unsafe extern "C" fn(usize, u8) -> i32) else {
                return super::no_host_function(uc, "AudioQueueDispose");
            };
            let queue = handle_to_host(guest_queue);
            let status = runtime::without_gil(|| unsafe { dispose(queue, immediate) });
            if status == 0 {
                forget_handle(guest_queue);
                cleanup_disposed_queue(queue);
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueOfflineRender",
        handler!(|uc, args| {
            let (queue, stamp, guest_buffer, frames) = (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            type Render = unsafe extern "C" fn(usize, *const u8, usize, u32) -> i32;
            let Some(render) = host_fn!("AudioQueueOfflineRender": Render) else {
                return super::no_host_function(uc, "AudioQueueOfflineRender");
            };
            let Some(buffer) = find_buffer(guest_buffer) else {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            };
            let host_stamp = mem().host_or_null(stamp);
            let status = runtime::without_gil(|| unsafe { render(queue, host_stamp, buffer.host, frames) });
            if status == 0 {
                sync_host_to_guest_buffer(&buffer);
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueAddPropertyListener",
        handler!(|uc, args| {
            let (queue, property, listener, user_data) =
                (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            type Add = unsafe extern "C" fn(usize, u32, usize, usize) -> i32;
            let Some(add) = host_fn!("AudioQueueAddPropertyListener": Add) else {
                return super::no_host_function(uc, "AudioQueueAddPropertyListener");
            };
            if listener == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
            LISTENER_TARGETS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, (listener, user_data));
            PROPERTY_LISTENERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert((queue, property, listener, user_data), key);
            Ret::U32(unsafe { add(queue, property, property_trampoline as usize, key) } as u32)
        })
        .unwrap(),
    );

    super::super::function(
        "AudioQueueRemovePropertyListener",
        handler!(|uc, args| {
            let (queue, property, listener, user_data) =
                (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            type Remove = unsafe extern "C" fn(usize, u32, usize, usize) -> i32;
            let Some(remove) = host_fn!("AudioQueueRemovePropertyListener": Remove) else {
                return super::no_host_function(uc, "AudioQueueRemovePropertyListener");
            };
            let key = PROPERTY_LISTENERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&(queue, property, listener, user_data)));
            let Some(key) = key else {
                return Ret::U32(0);
            };
            LISTENER_TARGETS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            Ret::U32(unsafe { remove(queue, property, property_trampoline as usize, key) } as u32)
        })
        .unwrap(),
    );
}

fn allocate_guest_buffer(uc: &mut runtime::Uc, queue: usize, size: u32, descriptions: u32, out: u32) -> Ret {
    type AllocWith = unsafe extern "C" fn(usize, u32, u32, *mut usize) -> i32;
    let Some(allocate) = host_fn!("AudioQueueAllocateBufferWithPacketDescriptions": AllocWith) else {
        return super::no_host_function(uc, "AudioQueueAllocateBufferWithPacketDescriptions");
    };
    if out == 0 {
        return Ret::U32(AUDIO_PARAM_ERROR as u32);
    }
    let mut host_buffer = 0usize;
    let status = unsafe { allocate(queue, size, descriptions, &mut host_buffer) };
    if status != 0 {
        mem().write_u32(out, 0);
        return Ret::U32(status as u32);
    }
    let data_offset = GUEST_BUFFER_HEADER;
    let desc_offset = (data_offset + size + 7) & !7;
    let total = desc_offset + descriptions.saturating_mul(PACKET_DESCRIPTION_SIZE);
    let guest_buffer = super::super::alloc(total);
    if guest_buffer == 0 {
        if let Some(free_buffer) = host_fn!("AudioQueueFreeBuffer": unsafe extern "C" fn(usize, usize) -> i32) {
            unsafe { free_buffer(queue, host_buffer) };
        }
        mem().write_u32(out, 0);
        return Ret::U32(AUDIO_MEM_FULL_ERROR as u32);
    }
    unsafe { std::ptr::write_bytes(mem().host(guest_buffer), 0, total as usize) };
    let guest_data = guest_buffer + data_offset;
    let guest_descriptions = if descriptions > 0 {
        guest_buffer + desc_offset
    } else {
        0
    };
    let memory = mem();
    memory.write_u32(guest_buffer, size);
    memory.write_u32(guest_buffer + 4, guest_data);
    memory.write_u32(guest_buffer + 8, 0);
    memory.write_u32(guest_buffer + 12, 0);
    memory.write_u32(guest_buffer + 16, descriptions);
    memory.write_u32(guest_buffer + 20, guest_descriptions);
    memory.write_u32(guest_buffer + 24, 0);
    let record = QueueBuffer {
        queue,
        host: host_buffer,
        guest: guest_buffer,
        guest_data,
        guest_descriptions,
        capacity: size,
        description_capacity: descriptions,
    };
    BUFFERS_BY_GUEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(guest_buffer, record);
    BUFFERS_BY_HOST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(host_buffer, guest_buffer);
    memory.write_u32(out, guest_buffer);
    Ret::U32(0)
}

fn find_buffer(guest_buffer: u32) -> Option<QueueBuffer> {
    BUFFERS_BY_GUEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&guest_buffer)
        .copied()
}

fn remove_buffer(guest_buffer: u32) -> Option<QueueBuffer> {
    let buffer = BUFFERS_BY_GUEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()?
        .remove(&guest_buffer)?;
    BUFFERS_BY_HOST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&buffer.host));
    Some(buffer)
}

fn cleanup_disposed_queue(queue: usize) {
    let stale_buffers: Vec<QueueBuffer> = {
        let mut guest_table = BUFFERS_BY_GUEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut removed = Vec::new();
        if let Some(map) = guest_table.as_mut() {
            let keys: Vec<u32> = map
                .iter()
                .filter_map(|(&guest_key, record)| (record.queue == queue).then_some(guest_key))
                .collect();
            for guest_key in keys {
                if let Some(record) = map.remove(&guest_key) {
                    removed.push(record);
                }
            }
        }
        removed
    };
    if !stale_buffers.is_empty() {
        let mut host_table = BUFFERS_BY_HOST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(map) = host_table.as_mut() {
            for record in &stale_buffers {
                map.remove(&record.host);
            }
        }
        for record in stale_buffers {
            super::super::free(record.guest);
        }
    }
    let callback_key = QUEUE_CALLBACK_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&queue));
    if let Some(key) = callback_key {
        if let Some(map) = OUTPUT_CALLBACKS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            map.remove(&key);
        }
    }
    let listener_keys: Vec<usize> = {
        let mut listeners = PROPERTY_LISTENERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut removed = Vec::new();
        if let Some(map) = listeners.as_mut() {
            let keys: Vec<(usize, u32, u32, u32)> = map
                .keys()
                .copied()
                .filter(|&(entry_queue, _, _, _)| entry_queue == queue)
                .collect();
            for entry in keys {
                if let Some(key) = map.remove(&entry) {
                    removed.push(key);
                }
            }
        }
        removed
    };
    if !listener_keys.is_empty() {
        if let Some(map) = LISTENER_TARGETS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            for key in listener_keys {
                map.remove(&key);
            }
        }
    }
}

fn sync_guest_to_host_buffer(guest_buffer: u32) -> Option<QueueBuffer> {
    let buffer = find_buffer(guest_buffer)?;
    let memory = mem();
    let byte_size = memory.read_u32(guest_buffer + 8).min(buffer.capacity);
    let host_data = unsafe { *((buffer.host + 8) as *const usize) };
    if byte_size > 0 && host_data != 0 {
        let bytes = memory.bytes(buffer.guest_data, byte_size as usize);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), host_data as *mut u8, byte_size as usize) };
    }
    unsafe { *((buffer.host + 0x10) as *mut u32) = byte_size };
    let desc_count = memory.read_u32(guest_buffer + 24).min(buffer.description_capacity);
    let host_descs = unsafe { *((buffer.host + 0x28) as *const usize) };
    if desc_count > 0 && buffer.guest_descriptions != 0 && host_descs != 0 {
        let length = (desc_count * PACKET_DESCRIPTION_SIZE) as usize;
        let bytes = memory.bytes(buffer.guest_descriptions, length);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), host_descs as *mut u8, length) };
    }
    unsafe { *((buffer.host + 0x30) as *mut u32) = desc_count };
    Some(buffer)
}

fn sync_host_to_guest_buffer(buffer: &QueueBuffer) {
    let byte_size = unsafe { *((buffer.host + 0x10) as *const u32) }.min(buffer.capacity);
    let host_data = unsafe { *((buffer.host + 8) as *const usize) };
    if byte_size > 0 && host_data != 0 {
        let slice = unsafe { std::slice::from_raw_parts(host_data as *const u8, byte_size as usize) };
        mem().write_bytes(buffer.guest_data, slice);
    }
    mem().write_u32(buffer.guest + 8, byte_size);
}

extern "C" fn output_trampoline(key: usize, host_queue: usize, host_buffer: usize) {
    let callback = OUTPUT_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some((guest_callback, guest_user)) = callback else {
        return;
    };
    let guest_buffer = BUFFERS_BY_HOST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&host_buffer).copied())
        .unwrap_or(0);
    if guest_buffer == 0 {
        return;
    }
    let _gil = runtime::hold_gil();
    let guest_queue = handle_to_guest(host_queue);
    let uc = runtime::engine();
    if let Err(error) = super::super::call(uc, guest_callback, &[guest_user, guest_queue, guest_buffer]) {
        runtime::stop_with_fault(uc, format!("AudioQueue output callback: {error}"));
    }
}

extern "C" fn property_trampoline(key: usize, host_queue: usize, property_id: u32) {
    let target = LISTENER_TARGETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some((guest_listener, guest_user)) = target else {
        return;
    };
    let _gil = runtime::hold_gil();
    let guest_queue = handle_to_guest(host_queue);
    let uc = runtime::engine();
    if let Err(error) = super::super::call(uc, guest_listener, &[guest_user, guest_queue, property_id]) {
        runtime::stop_with_fault(uc, format!("AudioQueue property listener: {error}"));
    }
}

//! Additional AudioToolbox 32-bit callback and pointer-layout bridges.
//!
//! Used by `apple::register`. Bridges `AudioSessionGetPropertySize` pointer-sized CF properties,
//! `AudioFileStreamOpen`/`Close` guest callbacks, `AudioConverterFillComplexBuffer` guest input
//! callbacks and `AudioBufferList` layout, and `MusicEventIteratorGetEventInfo` guest payload copy.
//!
//! Uses `super::audio::with_host_buffer_list`, `arm32_bridge::engine::runtime`, and
//! `crate::apple::audio::extended_audio_file`.
//!
//! Main parts, in order: constants and callback tables, public `register`, and private callback
//! trampolines and guest buffer helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::audio::extended_audio_file::{BUFFER_LIST_FIRST, BUFFER_SIZE};

use super::audio::with_host_buffer_list;
use super::{forget_handle, handle_to_guest, handle_to_host, host_fn};

const AUDIO_PARAM_ERROR: i32 = -50;
const AUDIO_SESSION_ROUTE: u32 = u32::from_be_bytes(*b"rout");
const AUDIO_SESSION_ROUTE_DESCRIPTION: u32 = u32::from_be_bytes(*b"rdes");
const GUEST_BUFFER_STRIDE: u32 = 12;
const PACKET_DESCRIPTION_SIZE: usize = 16;

#[derive(Clone, Copy)]
struct StreamCallbackState {
    client_data: u32,
    property_proc: u32,
    packets_proc: u32,
}

#[derive(Clone, Copy)]
struct ConverterCallbackState {
    guest_converter: u32,
    input_proc: u32,
    user_data: u32,
}

static NEXT_CALLBACK_KEY: AtomicUsize = AtomicUsize::new(1);
static STREAM_CALLBACKS: Mutex<Option<HashMap<usize, StreamCallbackState>>> = Mutex::new(None);
static STREAM_KEYS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
static CONVERTER_CALLBACKS: Mutex<Option<HashMap<usize, ConverterCallbackState>>> = Mutex::new(None);
static ITERATOR_BUFFERS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);

/// Registers the callback and layout-sensitive AudioToolbox 32-bit bridges.
pub fn register() {
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };

    function(
        "AudioSessionGetPropertySize",
        handler!(|uc, args| {
            let (property, out_size) = (args.u32(), args.u32());
            let Some(get_size) = host_fn!("AudioSessionGetPropertySize": unsafe extern "C" fn(u32, *mut u32) -> i32)
            else {
                return super::no_host_function(uc, "AudioSessionGetPropertySize");
            };
            let mut size_value = 0u32;
            let status = unsafe { get_size(property, &mut size_value) };
            if status == 0 && out_size != 0 {
                let guest_size = if property == AUDIO_SESSION_ROUTE || property == AUDIO_SESSION_ROUTE_DESCRIPTION {
                    4
                } else {
                    size_value
                };
                mem().write_u32(out_size, guest_size);
            }
            Ret::U32(status as u32)
        }),
    );

    function(
        "AudioFileStreamOpen",
        handler!(|uc, args| {
            let (client_data, property_proc, packets_proc, hint, out_stream) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            type OpenFunction = unsafe extern "C" fn(usize, usize, usize, u32, *mut usize) -> i32;
            let Some(open) = host_fn!("AudioFileStreamOpen": OpenFunction) else {
                return super::no_host_function(uc, "AudioFileStreamOpen");
            };
            if out_stream == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
            STREAM_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    StreamCallbackState {
                        client_data,
                        property_proc,
                        packets_proc,
                    },
                );
            let property_trampoline = if property_proc != 0 {
                stream_property_trampoline as usize
            } else {
                0
            };
            let packets_trampoline = if packets_proc != 0 {
                stream_packets_trampoline as usize
            } else {
                0
            };
            let mut host_stream = 0usize;
            let status = unsafe { open(key, property_trampoline, packets_trampoline, hint, &mut host_stream) };
            if status == 0 {
                STREAM_KEYS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(host_stream, key);
                mem().write_u32(out_stream, handle_to_guest(host_stream));
            } else {
                STREAM_CALLBACKS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
                mem().write_u32(out_stream, 0);
            }
            Ret::U32(status as u32)
        }),
    );

    function(
        "AudioFileStreamClose",
        handler!(|uc, args| {
            let host_stream = forget_handle(args.u32());
            let Some(close) = host_fn!("AudioFileStreamClose": unsafe extern "C" fn(usize) -> i32) else {
                return super::no_host_function(uc, "AudioFileStreamClose");
            };
            let removed_key = STREAM_KEYS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&host_stream));
            if let Some(key) = removed_key {
                STREAM_CALLBACKS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .as_mut()
                    .and_then(|table| table.remove(&key));
            }
            Ret::U32(unsafe { close(host_stream) } as u32)
        }),
    );

    function(
        "AudioConverterFillComplexBuffer",
        handler!(|uc, args| {
            let (guest_converter, input_proc, user_data, io_packets, output_list, out_descriptions) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            type FillComplexFunction = unsafe extern "C" fn(usize, usize, usize, *mut u32, *mut u8, *mut u8) -> i32;
            let Some(fill) = host_fn!("AudioConverterFillComplexBuffer": FillComplexFunction) else {
                return super::no_host_function(uc, "AudioConverterFillComplexBuffer");
            };
            if input_proc == 0 || io_packets == 0 || output_list == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let host_converter = handle_to_host(guest_converter);
            let key = NEXT_CALLBACK_KEY.fetch_add(1, Ordering::Relaxed);
            CONVERTER_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    ConverterCallbackState {
                        guest_converter,
                        input_proc,
                        user_data,
                    },
                );
            let status = with_host_buffer_list(output_list, |host_output| unsafe {
                fill(
                    host_converter,
                    converter_complex_trampoline as usize,
                    key,
                    mem().host_or_null(io_packets) as *mut u32,
                    host_output as *mut u8,
                    mem().host_or_null(out_descriptions),
                )
            })
            .unwrap_or(AUDIO_PARAM_ERROR);
            CONVERTER_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            Ret::U32(status as u32)
        }),
    );

    function(
        "MusicEventIteratorGetEventInfo",
        handler!(|uc, args| {
            let (guest_iterator, out_timestamp, out_type, out_data, out_size) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            type GetInfoFunction = unsafe extern "C" fn(usize, *mut f64, *mut u32, *mut *const u8, *mut u32) -> i32;
            let Some(get_info) = host_fn!("MusicEventIteratorGetEventInfo": GetInfoFunction) else {
                return super::no_host_function(uc, "MusicEventIteratorGetEventInfo");
            };
            let host_iterator = handle_to_host(guest_iterator);
            let (mut timestamp, mut event_type, mut host_data, mut data_size) =
                (0.0f64, 0u32, std::ptr::null::<u8>(), 0u32);
            let status = unsafe {
                get_info(
                    host_iterator,
                    &mut timestamp,
                    &mut event_type,
                    &mut host_data,
                    &mut data_size,
                )
            };
            if status == 0 {
                if out_timestamp != 0 {
                    mem().write_u64(out_timestamp, timestamp.to_bits());
                }
                if out_type != 0 {
                    mem().write_u32(out_type, event_type);
                }
                if out_size != 0 {
                    mem().write_u32(out_size, data_size);
                }
                if out_data != 0 {
                    let guest_payload = replace_iterator_buffer(host_iterator, host_data, data_size);
                    mem().write_u32(out_data, guest_payload);
                }
            }
            Ret::U32(status as u32)
        }),
    );

    function(
        "DisposeMusicEventIterator",
        handler!(|uc, args| {
            let host_iterator = forget_handle(args.u32());
            let Some(dispose) = host_fn!("DisposeMusicEventIterator": unsafe extern "C" fn(usize) -> i32) else {
                return super::no_host_function(uc, "DisposeMusicEventIterator");
            };
            free_iterator_buffer(host_iterator);
            Ret::U32(unsafe { dispose(host_iterator) } as u32)
        }),
    );
}

fn replace_iterator_buffer(host_iterator: usize, host_data: *const u8, data_size: u32) -> u32 {
    free_iterator_buffer(host_iterator);
    if host_data.is_null() {
        return 0;
    }
    let guest_buffer = super::super::alloc(data_size.max(1));
    if guest_buffer == 0 {
        return 0;
    }
    if data_size > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(host_data, data_size as usize) };
        mem().write_bytes(guest_buffer, bytes);
    }
    ITERATOR_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(host_iterator, guest_buffer);
    guest_buffer
}

fn free_iterator_buffer(host_iterator: usize) {
    let previous = ITERATOR_BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&host_iterator));
    if let Some(address) = previous {
        if address != 0 {
            super::super::free(address);
        }
    }
}

extern "C" fn stream_property_trampoline(key: usize, host_stream: usize, property_id: u32, io_flags: *mut u32) {
    let entry = STREAM_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return;
    };
    if state.property_proc == 0 {
        return;
    }
    let _gil = runtime::hold_gil();
    let guest_flags = super::super::alloc(4);
    if guest_flags == 0 {
        return;
    }
    let initial_flags = if io_flags.is_null() { 0 } else { unsafe { *io_flags } };
    mem().write_u32(guest_flags, initial_flags);
    let uc = runtime::engine();
    let guest_stream = handle_to_guest(host_stream);
    let _ = super::super::call(
        uc,
        state.property_proc,
        &[state.client_data, guest_stream, property_id, guest_flags],
    );
    if !io_flags.is_null() {
        unsafe { *io_flags = mem().read_u32(guest_flags) };
    }
    super::super::free(guest_flags);
}

extern "C" fn stream_packets_trampoline(
    key: usize,
    byte_count: u32,
    packet_count: u32,
    input_data: *const u8,
    packet_descriptions: *mut u8,
) {
    let entry = STREAM_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return;
    };
    if state.packets_proc == 0 {
        return;
    }
    let _gil = runtime::hold_gil();
    let guest_data = if byte_count > 0 && !input_data.is_null() {
        let buffer = super::super::alloc(byte_count);
        if buffer != 0 {
            let slice = unsafe { std::slice::from_raw_parts(input_data, byte_count as usize) };
            mem().write_bytes(buffer, slice);
        }
        buffer
    } else {
        0
    };
    let description_bytes = (packet_count as usize).saturating_mul(PACKET_DESCRIPTION_SIZE);
    let guest_descriptions = if !packet_descriptions.is_null() && description_bytes > 0 {
        let buffer = super::super::alloc(description_bytes as u32);
        if buffer != 0 {
            let slice = unsafe { std::slice::from_raw_parts(packet_descriptions, description_bytes) };
            mem().write_bytes(buffer, slice);
        }
        buffer
    } else {
        0
    };
    let uc = runtime::engine();
    let _ = super::super::call(
        uc,
        state.packets_proc,
        &[
            state.client_data,
            byte_count,
            packet_count,
            guest_data,
            guest_descriptions,
        ],
    );
    if guest_data != 0 {
        super::super::free(guest_data);
    }
    if guest_descriptions != 0 {
        super::super::free(guest_descriptions);
    }
}

extern "C" fn converter_complex_trampoline(
    _host_converter: usize,
    io_packets: *mut u32,
    io_data: *mut u8,
    out_descriptions: *mut *mut u8,
    key: usize,
) -> i32 {
    let entry = CONVERTER_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some(state) = entry else {
        return AUDIO_PARAM_ERROR;
    };
    if io_packets.is_null() || io_data.is_null() {
        return AUDIO_PARAM_ERROR;
    }
    let _gil = runtime::hold_gil();
    let buffer_count = unsafe { *(io_data as *const u32) };
    let guest_packets = super::super::alloc(4);
    let guest_list = super::super::alloc(4 + buffer_count.max(1) * GUEST_BUFFER_STRIDE);
    let guest_description_slot = super::super::alloc(4);
    if guest_packets == 0 || guest_list == 0 || guest_description_slot == 0 {
        for pointer in [guest_packets, guest_list, guest_description_slot] {
            if pointer != 0 {
                super::super::free(pointer);
            }
        }
        return AUDIO_PARAM_ERROR;
    }
    mem().write_u32(guest_packets, unsafe { *io_packets });
    mem().write_u32(guest_list, buffer_count);
    mem().write_u32(guest_description_slot, 0);
    for i in 0..buffer_count {
        let host_entry = unsafe { io_data.add(BUFFER_LIST_FIRST + i as usize * BUFFER_SIZE) };
        let channels = unsafe { *(host_entry as *const u32) };
        let guest_entry = guest_list + 4 + i * GUEST_BUFFER_STRIDE;
        mem().write_u32(guest_entry, channels);
        mem().write_u32(guest_entry + 4, 0);
        mem().write_u32(guest_entry + 8, 0);
    }
    let uc = runtime::engine();
    let status = match super::super::call(
        uc,
        state.input_proc,
        &[
            state.guest_converter,
            guest_packets,
            guest_list,
            guest_description_slot,
            state.user_data,
        ],
    ) {
        Ok(value) => value as u32 as i32,
        Err(_) => AUDIO_PARAM_ERROR,
    };
    unsafe { *io_packets = mem().read_u32(guest_packets) };
    for i in 0..buffer_count {
        let guest_entry = guest_list + 4 + i * GUEST_BUFFER_STRIDE;
        let channels = mem().read_u32(guest_entry);
        let byte_size = mem().read_u32(guest_entry + 4);
        let data_address = mem().read_u32(guest_entry + 8);
        let host_entry = unsafe { io_data.add(BUFFER_LIST_FIRST + i as usize * BUFFER_SIZE) };
        unsafe {
            *(host_entry as *mut u32) = channels;
            *(host_entry.add(4) as *mut u32) = byte_size;
            *(host_entry.add(8) as *mut *mut u8) = mem().host_or_null(data_address);
        }
    }
    if !out_descriptions.is_null() {
        let guest_description_address = mem().read_u32(guest_description_slot);
        unsafe { *out_descriptions = mem().host_or_null(guest_description_address) };
    }
    super::super::free(guest_packets);
    super::super::free(guest_list);
    super::super::free(guest_description_slot);
    status
}

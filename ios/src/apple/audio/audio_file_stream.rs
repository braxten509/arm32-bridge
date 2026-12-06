//! AudioToolbox `AudioFileStream` incremental audio container parser and callback dispatcher.
//!
//! Used by `apple::register` to expose `AudioFileStreamOpen`, `AudioFileStreamParseBytes`,
//! `AudioFileStreamSeek`, `AudioFileStreamGetProperty*`, `AudioFileStreamSetProperty`, and
//! `AudioFileStreamClose`. Uses `audio_file` and `loader::symbols`.
//!
//! Main parts, in order: status/property constants, stream parser state table, `register()`,
//! `AudioFileStream*` C ABI entry points, and private property/packet emission helpers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::audio_file::{self, four, Parsed};
use crate::loader::symbols::{leak, Registry};

const PARAMETER_ERROR: i32 = -50;
const UNSUPPORTED_PROPERTY: i32 = four(b"pty?") as i32;
const BAD_PROPERTY_SIZE: i32 = four(b"!siz") as i32;
const CANT_SEEK: i32 = four(b"cant") as i32;
const DISCONTINUITY_FLAG: u32 = 1;
const PACKET_DESCRIPTION_SIZE: usize = 16;

const READY_TO_PRODUCE_PACKETS: u32 = four(b"redy");
const FILE_FORMAT: u32 = four(b"ffmt");
const DATA_FORMAT: u32 = four(b"dfmt");
const FORMAT_LIST: u32 = four(b"flst");
const MAGIC_COOKIE_DATA: u32 = four(b"mgic");
const AUDIO_DATA_BYTE_COUNT: u32 = four(b"bcnt");
const AUDIO_DATA_PACKET_COUNT: u32 = four(b"pcnt");
const MAXIMUM_PACKET_SIZE: u32 = four(b"psze");
const DATA_OFFSET: u32 = four(b"doff");
const CHANNEL_LAYOUT: u32 = four(b"cmap");
const PACKET_TO_FRAME: u32 = four(b"pkfr");
const FRAME_TO_PACKET: u32 = four(b"frpk");
const PACKET_SIZE_UPPER_BOUND: u32 = four(b"pkub");
const AVERAGE_BYTES_PER_PACKET: u32 = four(b"abpp");
const BIT_RATE: u32 = four(b"brat");
const PRODUCE_PACKETS_LIMIT: u32 = four(b"pplt");

static STREAMS: Mutex<Option<HashMap<usize, Arc<Mutex<StreamState>>>>> = Mutex::new(None);

type PropertyListenerCallback = extern "C" fn(usize, usize, u32, *mut u32);
type PacketsCallback = extern "C" fn(usize, u32, u32, *const u8, *mut u8);

struct StreamState {
    client_data: usize,
    property_listener: usize,
    packets_listener: usize,
    buffer: Vec<u8>,
    raw_seek_buffer: Vec<u8>,
    streaming_raw: bool,
    parsed: Option<Parsed>,
    announced_ready: bool,
    emitted_packets: u64,
    packet_limit: u32,
}

/// Registers all 7 `AudioFileStream*` C functions in the symbol table.
pub fn register(registry: &mut Registry) {
    registry.function("AudioFileStreamOpen", stream_open as usize);
    registry.function("AudioFileStreamParseBytes", stream_parse_bytes as usize);
    registry.function("AudioFileStreamSeek", stream_seek as usize);
    registry.function("AudioFileStreamGetPropertyInfo", stream_get_property_info as usize);
    registry.function("AudioFileStreamGetProperty", stream_get_property as usize);
    registry.function("AudioFileStreamSetProperty", stream_set_property as usize);
    registry.function("AudioFileStreamClose", stream_close as usize);
}

fn find_stream(handle: usize) -> Option<Arc<Mutex<StreamState>>> {
    STREAMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

extern "C" fn stream_open(
    client_data: usize,
    property_listener: usize,
    packets_listener: usize,
    _file_type_hint: u32,
    out_stream: *mut usize,
) -> i32 {
    if out_stream.is_null() {
        return PARAMETER_ERROR;
    }
    let handle = leak([0usize; 2]);
    let state = Arc::new(Mutex::new(StreamState {
        client_data,
        property_listener,
        packets_listener,
        buffer: Vec::new(),
        raw_seek_buffer: Vec::new(),
        streaming_raw: false,
        parsed: None,
        announced_ready: false,
        emitted_packets: 0,
        packet_limit: 0,
    }));
    STREAMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, state);
    unsafe { *out_stream = handle };
    0
}

extern "C" fn stream_parse_bytes(handle: usize, byte_count: u32, data: *const u8, flags: u32) -> i32 {
    let Some(stream) = find_stream(handle) else {
        return PARAMETER_ERROR;
    };
    if byte_count > 0 && data.is_null() {
        return PARAMETER_ERROR;
    }
    let incoming = if byte_count > 0 {
        unsafe { std::slice::from_raw_parts(data, byte_count as usize) }
    } else {
        &[]
    };

    let (client_data, property_listener, packets_listener, announce_list, packet_batch) = {
        let mut state = stream.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if flags & DISCONTINUITY_FLAG != 0 {
            if state.parsed.is_some() {
                state.raw_seek_buffer.clear();
                state.streaming_raw = true;
            } else {
                state.buffer.clear();
                state.announced_ready = false;
                state.emitted_packets = 0;
            }
        }
        if state.streaming_raw {
            let stream_state = &mut *state;
            stream_state.raw_seek_buffer.extend_from_slice(incoming);
            let limit = stream_state.packet_limit;
            let batch = if let Some(parsed) = stream_state.parsed.as_ref() {
                collect_raw_packets(parsed, &mut stream_state.raw_seek_buffer, limit)
            } else {
                None
            };
            (
                stream_state.client_data,
                stream_state.property_listener,
                stream_state.packets_listener,
                Vec::new(),
                batch,
            )
        } else {
            state.buffer.extend_from_slice(incoming);
            let parsed = match audio_file::parse(&state.buffer) {
                Ok(parsed) => parsed,
                Err(_) => return 0,
            };
            let mut announce = Vec::new();
            if !state.announced_ready {
                state.announced_ready = true;
                announce.extend_from_slice(&[
                    FILE_FORMAT,
                    DATA_FORMAT,
                    DATA_OFFSET,
                    AUDIO_DATA_BYTE_COUNT,
                    AUDIO_DATA_PACKET_COUNT,
                    MAXIMUM_PACKET_SIZE,
                    PACKET_SIZE_UPPER_BOUND,
                    BIT_RATE,
                ]);
                if !parsed.cookie.is_empty() {
                    announce.push(MAGIC_COOKIE_DATA);
                }
                if !parsed.layout.is_empty() {
                    announce.push(CHANNEL_LAYOUT);
                }
                announce.push(READY_TO_PRODUCE_PACKETS);
            }
            let limit = state.packet_limit;
            let batch = collect_new_packets(&parsed, &mut state.emitted_packets, limit);
            state.parsed = Some(parsed);
            (
                state.client_data,
                state.property_listener,
                state.packets_listener,
                announce,
                batch,
            )
        }
    };

    if property_listener != 0 {
        let callback: PropertyListenerCallback = unsafe { std::mem::transmute(property_listener) };
        for property_id in announce_list {
            let mut listener_flags = 0u32;
            callback(client_data, handle, property_id, &mut listener_flags);
        }
    }

    if let Some((packet_bytes, packet_count, mut descriptions)) = packet_batch {
        if packets_listener != 0 && packet_count > 0 {
            let callback: PacketsCallback = unsafe { std::mem::transmute(packets_listener) };
            let description_pointer = if descriptions.is_empty() {
                std::ptr::null_mut()
            } else {
                descriptions.as_mut_ptr()
            };
            callback(
                client_data,
                packet_bytes.len() as u32,
                packet_count,
                packet_bytes.as_ptr(),
                description_pointer,
            );
        }
    }
    0
}

extern "C" fn stream_seek(
    handle: usize,
    packet_offset: i64,
    out_data_byte_offset: *mut i64,
    io_flags: *mut u32,
) -> i32 {
    let Some(stream) = find_stream(handle) else {
        return PARAMETER_ERROR;
    };
    if packet_offset < 0 || out_data_byte_offset.is_null() {
        return PARAMETER_ERROR;
    }
    let mut state = stream.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(parsed) = state.parsed.as_ref() else {
        return CANT_SEEK;
    };
    let byte_offset = if let Some(packet) = parsed.packet(packet_offset as u64) {
        packet.offset as i64
    } else if parsed.format.bytes_per_packet > 0 {
        packet_offset.saturating_mul(parsed.format.bytes_per_packet as i64)
    } else {
        return CANT_SEEK;
    };
    state.emitted_packets = packet_offset as u64;
    state.raw_seek_buffer.clear();
    state.streaming_raw = true;
    unsafe { *out_data_byte_offset = byte_offset };
    if !io_flags.is_null() {
        unsafe { *io_flags = 0 };
    }
    0
}

extern "C" fn stream_get_property_info(
    handle: usize,
    property_id: u32,
    out_size: *mut u32,
    out_writable: *mut u8,
) -> i32 {
    let Some(stream) = find_stream(handle) else {
        return PARAMETER_ERROR;
    };
    let state = stream.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((bytes, writable)) = stream_property_bytes(&state, property_id) else {
        return UNSUPPORTED_PROPERTY;
    };
    if !out_size.is_null() {
        unsafe { *out_size = bytes.len() as u32 };
    }
    if !out_writable.is_null() {
        unsafe { *out_writable = writable as u8 };
    }
    0
}

extern "C" fn stream_get_property(handle: usize, property_id: u32, io_size: *mut u32, out_data: *mut u8) -> i32 {
    let Some(stream) = find_stream(handle) else {
        return PARAMETER_ERROR;
    };
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER_ERROR;
    }
    let state = stream.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if matches!(property_id, PACKET_TO_FRAME | FRAME_TO_PACKET) {
        let Some(parsed) = state.parsed.as_ref() else {
            return UNSUPPORTED_PROPERTY;
        };
        if unsafe { *io_size } < 20 {
            return BAD_PROPERTY_SIZE;
        }
        translate_packet_frame(parsed, property_id, out_data);
        unsafe { *io_size = 20 };
        return 0;
    }
    let Some((bytes, _)) = stream_property_bytes(&state, property_id) else {
        return UNSUPPORTED_PROPERTY;
    };
    let room = unsafe { *io_size } as usize;
    if room < bytes.len() && !matches!(property_id, MAGIC_COOKIE_DATA | CHANNEL_LAYOUT | FORMAT_LIST) {
        return BAD_PROPERTY_SIZE;
    }
    let copied = room.min(bytes.len());
    unsafe {
        if copied > 0 {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, copied);
        }
        *io_size = copied as u32;
    }
    0
}

extern "C" fn stream_set_property(handle: usize, property_id: u32, data_size: u32, data: *const u8) -> i32 {
    let Some(stream) = find_stream(handle) else {
        return PARAMETER_ERROR;
    };
    if property_id == PRODUCE_PACKETS_LIMIT {
        if data.is_null() || data_size < 4 {
            return BAD_PROPERTY_SIZE;
        }
        let limit = unsafe { *(data as *const u32) };
        stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .packet_limit = limit;
        return 0;
    }
    UNSUPPORTED_PROPERTY
}

extern "C" fn stream_close(handle: usize) -> i32 {
    let removed = STREAMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&handle));
    if removed.is_some() {
        0
    } else {
        PARAMETER_ERROR
    }
}

fn stream_property_bytes(state: &StreamState, property_id: u32) -> Option<(Vec<u8>, bool)> {
    if property_id == READY_TO_PRODUCE_PACKETS {
        let ready = u32::from(state.parsed.is_some());
        return Some((ready.to_ne_bytes().to_vec(), false));
    }
    if property_id == PRODUCE_PACKETS_LIMIT {
        return Some((state.packet_limit.to_ne_bytes().to_vec(), true));
    }
    let parsed = state.parsed.as_ref()?;
    if property_id == AVERAGE_BYTES_PER_PACKET {
        let count = parsed.packet_count().max(1);
        let average = (parsed.data.len() as f64) / (count as f64);
        return Some((average.to_ne_bytes().to_vec(), false));
    }
    if matches!(property_id, PACKET_TO_FRAME | FRAME_TO_PACKET) {
        return Some((vec![0u8; 20], false));
    }
    audio_file::property(parsed, property_id).map(|bytes| (bytes, false))
}

fn collect_new_packets(
    parsed: &Parsed,
    emitted_packets: &mut u64,
    packet_limit: u32,
) -> Option<(Vec<u8>, u32, Vec<u8>)> {
    let total = parsed.packet_count();
    if *emitted_packets >= total {
        return None;
    }
    let available = total - *emitted_packets;
    let take = if packet_limit > 0 {
        available.min(packet_limit as u64)
    } else {
        available
    };
    let variable = !parsed.packets.is_empty() || parsed.format.bytes_per_packet == 0;
    let mut payload = Vec::new();
    let mut descriptions = if variable {
        Vec::with_capacity(take as usize * PACKET_DESCRIPTION_SIZE)
    } else {
        Vec::new()
    };
    let mut count = 0u32;
    for index in 0..take {
        let Some(packet) = parsed.packet(*emitted_packets + index) else {
            break;
        };
        let Some(slice) = parsed
            .data
            .get(packet.offset..packet.offset.saturating_add(packet.size as usize))
        else {
            break;
        };
        let start_offset = payload.len() as i64;
        payload.extend_from_slice(slice);
        if variable {
            let variable_frames = if parsed.format.frames_per_packet == 0 {
                packet.frames
            } else {
                0
            };
            descriptions.extend_from_slice(&start_offset.to_ne_bytes());
            descriptions.extend_from_slice(&variable_frames.to_ne_bytes());
            descriptions.extend_from_slice(&packet.size.to_ne_bytes());
        }
        count += 1;
    }
    *emitted_packets += count as u64;
    Some((payload, count, descriptions))
}

fn collect_raw_packets(
    parsed: &Parsed,
    raw_buffer: &mut Vec<u8>,
    packet_limit: u32,
) -> Option<(Vec<u8>, u32, Vec<u8>)> {
    let packet_size = parsed.format.bytes_per_packet as usize;
    if packet_size == 0 {
        return None;
    }
    let available = raw_buffer.len() / packet_size;
    let take = if packet_limit > 0 {
        available.min(packet_limit as usize)
    } else {
        available
    };
    if take == 0 {
        return None;
    }
    let byte_count = take * packet_size;
    let payload: Vec<u8> = raw_buffer.drain(..byte_count).collect();
    Some((payload, take as u32, Vec::new()))
}

fn translate_packet_frame(parsed: &Parsed, property_id: u32, out_data: *mut u8) {
    let frames_per_packet = parsed.format.frames_per_packet as i64;
    unsafe {
        let frame = out_data as *mut i64;
        let packet = out_data.add(8) as *mut i64;
        let offset = out_data.add(16) as *mut u32;
        if frames_per_packet > 0 {
            if property_id == PACKET_TO_FRAME {
                *frame = (*packet).saturating_mul(frames_per_packet);
            } else {
                *packet = (*frame).max(0) / frames_per_packet;
                *offset = ((*frame).max(0) % frames_per_packet) as u32;
            }
        } else if property_id == PACKET_TO_FRAME {
            let count = (*packet).clamp(0, parsed.packets.len() as i64) as usize;
            *frame = parsed.packets[..count].iter().map(|entry| entry.frames as i64).sum();
        } else {
            let mut accumulated = 0i64;
            let mut index = 0usize;
            while index < parsed.packets.len() && accumulated + parsed.packets[index].frames as i64 <= (*frame).max(0) {
                accumulated += parsed.packets[index].frames as i64;
                index += 1;
            }
            *packet = index as i64;
            *offset = ((*frame).max(0) - accumulated) as u32;
        }
    }
}

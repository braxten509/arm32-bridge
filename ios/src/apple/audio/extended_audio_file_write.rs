//! Writable `ExtAudioFile` creation, `AudioFileID` wrapping, property info, and PCM writing.
//!
//! Used by `extended_audio_file::register` to expose `ExtAudioFileCreateWithURL`,
//! `ExtAudioFileWrapAudioFileID`, `ExtAudioFileGetPropertyInfo`, `ExtAudioFileWrite`, and
//! `ExtAudioFileWriteAsync`. Uses `audio_file`, `audio_queue`, `extended_audio_file`,
//! `core_data::string`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: status/property constants, `WriteDestination` enum, `register()` and
//! flush helpers, and private C ABI entry points.

use std::collections::HashMap;

use super::audio_file::{self, four, Asbd, Parsed, FLAG_NON_INTERLEAVED, LPCM};
use super::audio_queue::{read_pcm, write_pcm, Decoder};
use super::extended_audio_file::{convert, ExtendedFile, BUFFER_LIST_FIRST, BUFFER_SIZE, FILES};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

const PARAMETER: i32 = -50;
const FILE_NOT_FOUND: i32 = -43;
const UNKNOWN_PROPERTY: i32 = four(b"who?") as i32;
const FORMAT_UNSUPPORTED: i32 = four(b"fmt?") as i32;
const FILE_DATA_FORMAT: u32 = four(b"ffmt");
const CLIENT_DATA_FORMAT: u32 = four(b"cfmt");
const FILE_LENGTH_FRAMES: u32 = four(b"#frm");
const FILE_CHANNEL_LAYOUT: u32 = four(b"fclo");
const CLIENT_CHANNEL_LAYOUT: u32 = four(b"cclo");
const AUDIO_FILE_PROPERTY: u32 = four(b"afil");
const AUDIO_CONVERTER_PROPERTY: u32 = four(b"acnv");
const ERASE_FILE_FLAG: u32 = 1;

/// Destination for a writable `ExtAudioFileRef`.
pub(super) enum WriteDestination {
    FilePath {
        path: String,
        file_type: u32,
        file_format: Asbd,
    },
    WrappedAudioFile {
        audio_file_id: usize,
        file_format: Asbd,
    },
}

/// Registers the additional `ExtAudioFile*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("ExtAudioFileCreateWithURL", create_with_url as usize);
    registry.function("ExtAudioFileWrapAudioFileID", wrap_audio_file_id as usize);
    registry.function("ExtAudioFileGetPropertyInfo", get_property_info as usize);
    registry.function("ExtAudioFileWrite", write_frames as usize);
    registry.function("ExtAudioFileWriteAsync", write_frames_async as usize);
}

/// Flushes a writable `ExtendedFile` to disk, returning `0` on success or `FILE_NOT_FOUND` on I/O failure.
pub(super) fn flush_on_dispose(file: &ExtendedFile) -> i32 {
    let Some(WriteDestination::FilePath {
        path,
        file_type,
        file_format,
    }) = file.write_destination.as_ref()
    else {
        return 0;
    };
    let encoded = encode_pcm_for_file(&file.decoded, file.channels, file.rate, file_format);
    let parsed = Parsed {
        file_type: *file_type,
        format: *file_format,
        data: encoded,
        ..Parsed::default()
    };
    let container = audio_file::serialize_container(&parsed);
    if std::fs::write(path, container).is_ok() {
        0
    } else {
        FILE_NOT_FOUND
    }
}

extern "C" fn create_with_url(
    url: Id,
    file_type: u32,
    stream_description: *const u8,
    _channel_layout: *const u8,
    flags: u32,
    out_file: *mut usize,
) -> i32 {
    if url == 0 || stream_description.is_null() || out_file.is_null() {
        return PARAMETER;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if path.is_empty() {
        return FILE_NOT_FOUND;
    }
    if flags & ERASE_FILE_FLAG == 0 && std::path::Path::new(&path).exists() {
        return -48;
    }
    let format = unsafe { Asbd::read(stream_description) };
    if format.channels == 0 || format.rate <= 0.0 {
        return FORMAT_UNSUPPORTED;
    }
    let file_format = if format.format == LPCM {
        format
    } else {
        audio_file::pcm(format.rate, format.channels, 16, false, false)
    };
    let entry = ExtendedFile {
        source: format,
        packet_table: None,
        rate: file_format.rate,
        channels: file_format.channels,
        decoded: Vec::new(),
        client: file_format,
        converted: Vec::new(),
        position: 0,
        write_destination: Some(WriteDestination::FilePath {
            path,
            file_type,
            file_format,
        }),
    };
    let flush_status = flush_on_dispose(&entry);
    if flush_status != 0 {
        return flush_status;
    }
    let id = leak(0u64);
    FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, entry);
    unsafe { *out_file = id };
    0
}

extern "C" fn wrap_audio_file_id(audio_file_id: usize, for_writing: u8, out_file: *mut usize) -> i32 {
    if audio_file_id == 0 || out_file.is_null() {
        return PARAMETER;
    }
    let Some(file) = audio_file::snapshot_file(audio_file_id) else {
        return PARAMETER;
    };
    let format = file.format;
    let (rate, decoded) = if for_writing != 0 {
        (format.rate, Vec::new())
    } else {
        match super::extended_audio_file::decode_parsed(&file) {
            Ok(decoded) => decoded,
            Err(_) => return FORMAT_UNSUPPORTED,
        }
    };
    let channels = format.channels.max(1);
    let client = if format.format == LPCM {
        format
    } else {
        audio_file::pcm(rate, channels, 16, false, false)
    };
    let entry = ExtendedFile {
        source: format,
        packet_table: Some((file.valid_frames(), file.priming, file.remainder)),
        rate,
        channels,
        converted: decoded.clone(),
        decoded,
        client,
        position: 0,
        write_destination: (for_writing != 0).then_some(WriteDestination::WrappedAudioFile {
            audio_file_id,
            file_format: client,
        }),
    };
    let id = leak(0u64);
    FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, entry);
    unsafe { *out_file = id };
    0
}

extern "C" fn get_property_info(id: usize, property: u32, out_size: *mut u32, out_writable: *mut u8) -> i32 {
    let exists = FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.contains_key(&id));
    if !exists {
        return PARAMETER;
    }
    let (size, writable) = match property {
        FILE_DATA_FORMAT => (40u32, false),
        CLIENT_DATA_FORMAT => (40u32, true),
        FILE_LENGTH_FRAMES => (8u32, false),
        FILE_CHANNEL_LAYOUT => (32u32, false),
        CLIENT_CHANNEL_LAYOUT => (32u32, true),
        AUDIO_FILE_PROPERTY | AUDIO_CONVERTER_PROPERTY => (8u32, false),
        _ => return UNKNOWN_PROPERTY,
    };
    if !out_size.is_null() {
        unsafe { *out_size = size };
    }
    if !out_writable.is_null() {
        unsafe { *out_writable = u8::from(writable) };
    }
    0
}

extern "C" fn write_frames_async(id: usize, frame_count: u32, buffer_list: *const u8) -> i32 {
    if frame_count == 0 && buffer_list.is_null() {
        let exists = FILES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|table| table.contains_key(&id));
        return if exists { 0 } else { PARAMETER };
    }
    write_frames(id, frame_count, buffer_list)
}

extern "C" fn write_frames(id: usize, frame_count: u32, buffer_list: *const u8) -> i32 {
    if buffer_list.is_null() {
        return PARAMETER;
    }
    let mut guard = FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = guard.as_mut().and_then(|table| table.get_mut(&id)) else {
        return PARAMETER;
    };
    let Some(incoming) = read_client_buffer_list(buffer_list, &file.client, frame_count as usize) else {
        return PARAMETER;
    };
    let resampled = convert(
        &incoming,
        file.client.channels,
        file.client.rate,
        file.channels,
        file.rate,
    );
    file.decoded.extend_from_slice(&resampled);
    file.converted.extend_from_slice(&incoming);
    file.position += frame_count as usize;
    match file.write_destination.as_ref() {
        Some(WriteDestination::FilePath { .. }) => flush_on_dispose(file),
        Some(WriteDestination::WrappedAudioFile {
            audio_file_id,
            file_format,
        }) => {
            let encoded = encode_pcm_for_file(&resampled, file.channels, file.rate, file_format);
            let target_id = *audio_file_id;
            drop(guard);
            audio_file::append_bytes_to_file(target_id, &encoded)
        }
        None => 0,
    }
}

fn read_client_buffer_list(buffer_list: *const u8, client: &Asbd, frame_count: usize) -> Option<Vec<f32>> {
    let buffer_count = unsafe { *(buffer_list as *const u32) } as usize;
    let channels = client.channels.max(1) as usize;
    let sample_bytes = client.bits.div_ceil(8).max(1) as usize;
    if client.flags & FLAG_NON_INTERLEAVED == 0 {
        if buffer_count < 1 {
            return None;
        }
        let entry = unsafe { buffer_list.add(BUFFER_LIST_FIRST) };
        let byte_len = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *const u8) };
        if data.is_null() {
            return None;
        }
        let stride = (client.bytes_per_frame as usize).max(sample_bytes * channels);
        let take = byte_len.min(frame_count.saturating_mul(stride));
        let slice = unsafe { std::slice::from_raw_parts(data, take) };
        let mut out = Vec::new();
        read_pcm(slice, client, &mut out);
        return Some(out);
    }
    if buffer_count < channels {
        return None;
    }
    let mut mono = *client;
    mono.channels = 1;
    mono.flags &= !FLAG_NON_INTERLEAVED;
    mono.bytes_per_frame = sample_bytes as u32;
    let mut planes = Vec::with_capacity(channels);
    let mut actual_frames = frame_count;
    for channel in 0..channels {
        let entry = unsafe { buffer_list.add(BUFFER_LIST_FIRST + channel * BUFFER_SIZE) };
        let byte_len = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *const u8) };
        if data.is_null() {
            return None;
        }
        actual_frames = actual_frames.min(byte_len / sample_bytes);
        let slice = unsafe { std::slice::from_raw_parts(data, actual_frames * sample_bytes) };
        let mut plane = Vec::with_capacity(actual_frames);
        read_pcm(slice, &mono, &mut plane);
        planes.push(plane);
    }
    let mut interleaved = Vec::with_capacity(actual_frames * channels);
    for frame in 0..actual_frames {
        for plane in &planes {
            interleaved.push(plane[frame]);
        }
    }
    Some(interleaved)
}

fn encode_pcm_for_file(samples: &[f32], channels: u32, rate: f64, file_format: &Asbd) -> Vec<u8> {
    let remapped = convert(samples, channels, rate, file_format.channels, file_format.rate);
    let dest_channels = file_format.channels.max(1) as usize;
    let frames = remapped.len() / dest_channels;
    let stride =
        (file_format.bytes_per_frame as usize).max(file_format.bits.div_ceil(8).max(1) as usize * dest_channels);
    let mut out = vec![0u8; frames * stride];
    write_pcm(&remapped, file_format, &mut out);
    out
}

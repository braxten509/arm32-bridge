//! AudioToolbox `AudioFormat` property queries and shared linear-PCM buffer-list helpers.
//!
//! Used by `audio_converter` for `AudioFormatGetProperty*` registration and `AudioBufferList`
//! PCM encoding/decoding. Uses `audio_file`, `audio_queue`, `extended_audio_file`,
//! `core_data::string`, and `loader::symbols`.
//!
//! Main parts, in order: format property constants, `register()`, `AudioFormat*` C ABI entry
//! points, and `AudioBufferList` read/write helpers.

use super::audio_file::{four, Asbd, FLAG_NON_INTERLEAVED, FLAG_PACKED, LPCM as LINEAR_PCM};
use super::audio_queue::{read_pcm, write_pcm};
use super::extended_audio_file::{convert, BUFFER_LIST_FIRST, BUFFER_SIZE};
use crate::apple::core_data::string;
use crate::loader::symbols::Registry;

const PARAMETER_ERROR: i32 = -50;
const PROPERTY_NOT_SUPPORTED: i32 = four(b"prop") as i32;
const BAD_PROPERTY_SIZE: i32 = four(b"!siz") as i32;
const ASBD_SIZE: usize = 40;

const FORMAT_INFO: u32 = four(b"fmti");
const FORMAT_NAME: u32 = four(b"fnam");
const DECODE_FORMAT_IDS: u32 = four(b"dcid");
const ENCODE_FORMAT_IDS: u32 = four(b"ecid");
const CHANNEL_LAYOUT_FOR_TAG: u32 = four(b"cmpl");
const TAG_FOR_CHANNEL_LAYOUT: u32 = four(b"cmpt");
const NUMBER_OF_CHANNELS_FOR_LAYOUT: u32 = four(b"nchm");
const FORMAT_IS_EXTERNALLY_FRAMED: u32 = four(b"fexf");
const FORMAT_IS_VARIABLE_BIT_RATE: u32 = four(b"fvbr");
const FORMAT_IS_HIGH_BIT_DEPTH: u32 = four(b"fhbd");
const BITMAP_FOR_LAYOUT_TAG: u32 = four(b"bmlt");
const CHANNEL_LAYOUT_FOR_BITMAP: u32 = four(b"lmnb");
const CHANNEL_LAYOUT_NAME: u32 = four(b"chan");
const CHANNEL_LAYOUT_SIMPLE_NAME: u32 = four(b"lsnm");

/// Registers `AudioFormatGetPropertyInfo` and `AudioFormatGetProperty`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioFormatGetPropertyInfo", format_get_property_info as usize);
    registry.function("AudioFormatGetProperty", format_get_property as usize);
}

/// Fills missing linear-PCM packet and frame sizes on `format`.
pub(super) fn normalize_format(mut format: Asbd) -> Asbd {
    if format.format == LINEAR_PCM && format.channels > 0 && format.bits > 0 {
        let sample_bytes = format.bits.div_ceil(8);
        let non_interleaved = format.flags & FLAG_NON_INTERLEAVED != 0;
        let expected_frame = if non_interleaved {
            sample_bytes
        } else {
            sample_bytes * format.channels
        };
        if format.frames_per_packet == 0 {
            format.frames_per_packet = 1;
        }
        if format.bytes_per_frame == 0 {
            format.bytes_per_frame = expected_frame;
        }
        if format.bytes_per_packet == 0 {
            format.bytes_per_packet = format.bytes_per_frame * format.frames_per_packet;
        }
    }
    format
}

/// Returns the byte stride of one frame in a single buffer for `format`.
pub(super) fn frame_stride(format: &Asbd) -> usize {
    let sample_bytes = format.bits.div_ceil(8).max(1) as usize;
    if format.flags & FLAG_NON_INTERLEAVED != 0 {
        (format.bytes_per_frame as usize).max(sample_bytes)
    } else {
        (format.bytes_per_frame as usize).max(sample_bytes * format.channels.max(1) as usize)
    }
}

/// Reads up to `max_frames` linear-PCM frames from an `AudioBufferList` into interleaved floats.
pub(super) fn read_buffer_list(list: *const u8, format: &Asbd, max_frames: usize) -> Option<Vec<f32>> {
    let count = unsafe { *(list as *const u32) } as usize;
    let channels = format.channels.max(1) as usize;
    let non_interleaved = format.flags & FLAG_NON_INTERLEAVED != 0;
    if !non_interleaved {
        if count < 1 {
            return None;
        }
        let entry = unsafe { list.add(BUFFER_LIST_FIRST) };
        let bytes_len = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *const u8) };
        if data.is_null() {
            return None;
        }
        let stride = frame_stride(format);
        let actual_bytes = bytes_len.min(max_frames.saturating_mul(stride));
        let slice = unsafe { std::slice::from_raw_parts(data, actual_bytes) };
        let mut out = Vec::new();
        read_pcm(slice, format, &mut out);
        return Some(out);
    }
    if count < channels {
        return None;
    }
    let mut mono = *format;
    mono.channels = 1;
    mono.flags &= !FLAG_NON_INTERLEAVED;
    mono.bytes_per_frame = format.bits.div_ceil(8);
    let stride = frame_stride(&mono);
    let mut planes = Vec::with_capacity(channels);
    let mut frames = max_frames;
    for channel in 0..channels {
        let entry = unsafe { list.add(BUFFER_LIST_FIRST + channel * BUFFER_SIZE) };
        let bytes_len = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *const u8) };
        if data.is_null() {
            return None;
        }
        frames = frames.min(bytes_len / stride);
        let slice = unsafe { std::slice::from_raw_parts(data, frames * stride) };
        let mut plane = Vec::with_capacity(frames);
        read_pcm(slice, &mono, &mut plane);
        planes.push(plane);
    }
    let mut interleaved = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        for plane in &planes {
            interleaved.push(plane[frame]);
        }
    }
    Some(interleaved)
}

/// Returns how many frames fit into `list` for `format`.
pub(super) fn output_list_capacity_frames(list: *const u8, format: &Asbd) -> usize {
    let count = unsafe { *(list as *const u32) } as usize;
    let non_interleaved = format.flags & FLAG_NON_INTERLEAVED != 0;
    let needed = if non_interleaved {
        format.channels.max(1) as usize
    } else {
        1
    };
    if count < needed {
        return 0;
    }
    let stride = frame_stride(format).max(1);
    let mut capacity = usize::MAX;
    for index in 0..needed {
        let entry = unsafe { list.add(BUFFER_LIST_FIRST + index * BUFFER_SIZE) };
        let bytes_len = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *const u8) };
        if data.is_null() {
            return 0;
        }
        capacity = capacity.min(bytes_len / stride);
    }
    if capacity == usize::MAX {
        0
    } else {
        capacity
    }
}

/// Sets every buffer's `mDataByteSize` in `list` to `bytes_len`.
pub(super) fn set_output_list_bytes(list: *mut u8, bytes_len: u32) {
    let count = unsafe { *(list as *const u32) } as usize;
    for index in 0..count {
        let entry = unsafe { list.add(BUFFER_LIST_FIRST + index * BUFFER_SIZE) };
        unsafe { *(entry.add(4) as *mut u32) = bytes_len };
    }
}

/// Writes `interleaved` floats into an `AudioBufferList` formatted as `format`.
pub(super) fn write_buffer_list(list: *mut u8, format: &Asbd, interleaved: &[f32]) -> bool {
    let count = unsafe { *(list as *const u32) } as usize;
    let channels = format.channels.max(1) as usize;
    let frames = interleaved.len() / channels;
    let non_interleaved = format.flags & FLAG_NON_INTERLEAVED != 0;
    if !non_interleaved {
        if count < 1 {
            return false;
        }
        let entry = unsafe { list.add(BUFFER_LIST_FIRST) };
        let room = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *mut u8) };
        if data.is_null() {
            return false;
        }
        let stride = frame_stride(format);
        let fit_frames = frames.min(room / stride.max(1));
        let byte_count = fit_frames * stride;
        let out_slice = unsafe { std::slice::from_raw_parts_mut(data, byte_count) };
        write_pcm(&interleaved[..fit_frames * channels], format, out_slice);
        unsafe { *(entry.add(4) as *mut u32) = byte_count as u32 };
        return true;
    }
    if count < channels {
        return false;
    }
    let mut mono = *format;
    mono.channels = 1;
    mono.flags &= !FLAG_NON_INTERLEAVED;
    mono.bytes_per_frame = format.bits.div_ceil(8);
    let stride = frame_stride(&mono);
    for channel in 0..channels {
        let entry = unsafe { list.add(BUFFER_LIST_FIRST + channel * BUFFER_SIZE) };
        let room = unsafe { *(entry.add(4) as *const u32) } as usize;
        let data = unsafe { *(entry.add(8) as *const *mut u8) };
        if data.is_null() {
            return false;
        }
        let fit_frames = frames.min(room / stride.max(1));
        let plane: Vec<f32> = interleaved
            .iter()
            .skip(channel)
            .step_by(channels)
            .take(fit_frames)
            .copied()
            .collect();
        let byte_count = fit_frames * stride;
        let out_slice = unsafe { std::slice::from_raw_parts_mut(data, byte_count) };
        write_pcm(&plane, &mono, out_slice);
        unsafe { *(entry.add(4) as *mut u32) = byte_count as u32 };
    }
    true
}

pub(super) fn asbd_bytes(format: &Asbd) -> [u8; ASBD_SIZE] {
    unsafe { std::mem::transmute(*format) }
}

/// Decodes interleaved linear PCM bytes and applies channel mapping and resampling.
pub(super) fn convert_interleaved_pcm(
    bytes: &[u8],
    source: &Asbd,
    destination: &Asbd,
    channel_map: &[i32],
) -> Vec<f32> {
    let mut floats = Vec::new();
    read_pcm(bytes, source, &mut floats);
    transform_samples(&floats, source, destination, channel_map)
}

/// Applies channel mapping and sample-rate conversion to interleaved float samples.
pub(super) fn transform_samples(samples: &[f32], source: &Asbd, destination: &Asbd, channel_map: &[i32]) -> Vec<f32> {
    let source_channels = source.channels.max(1) as usize;
    let dest_channels = destination.channels.max(1) as usize;
    let mapped = if channel_map.len() == dest_channels {
        let frames = samples.len() / source_channels;
        let mut out = Vec::with_capacity(frames * dest_channels);
        for frame in samples.chunks_exact(source_channels) {
            for &mapped_index in channel_map {
                if mapped_index >= 0 && (mapped_index as usize) < source_channels {
                    out.push(frame[mapped_index as usize]);
                } else {
                    out.push(0.0);
                }
            }
        }
        out
    } else {
        convert(samples, source.channels, source.rate, destination.channels, source.rate)
    };
    convert(
        &mapped,
        destination.channels,
        source.rate,
        destination.channels,
        destination.rate,
    )
}

extern "C" fn format_get_property_info(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    out_size: *mut u32,
) -> i32 {
    if out_size.is_null() {
        return PARAMETER_ERROR;
    }
    let Some(bytes) = audio_format_property(property_id, specifier_size, specifier) else {
        return PROPERTY_NOT_SUPPORTED;
    };
    unsafe { *out_size = bytes.len() as u32 };
    0
}

extern "C" fn format_get_property(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    io_size: *mut u32,
    out_data: *mut u8,
) -> i32 {
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER_ERROR;
    }
    if property_id == FORMAT_INFO {
        if unsafe { *io_size } < ASBD_SIZE as u32 {
            return BAD_PROPERTY_SIZE;
        }
        let mut format = unsafe { Asbd::read(out_data) };
        if format.format == LINEAR_PCM {
            if format.bits == 0 {
                format.bits = 16;
            }
            if format.channels == 0 {
                format.channels = 2;
            }
            if format.flags == 0 {
                format.flags = FLAG_PACKED;
            }
            format = normalize_format(format);
        }
        let raw = asbd_bytes(&format);
        unsafe {
            std::ptr::copy_nonoverlapping(raw.as_ptr(), out_data, ASBD_SIZE);
            *io_size = ASBD_SIZE as u32;
        }
        return 0;
    }
    let Some(bytes) = audio_format_property(property_id, specifier_size, specifier) else {
        return PROPERTY_NOT_SUPPORTED;
    };
    let room = unsafe { *io_size } as usize;
    if room < bytes.len() {
        return BAD_PROPERTY_SIZE;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, bytes.len());
        *io_size = bytes.len() as u32;
    }
    0
}

fn audio_format_property(property_id: u32, specifier_size: u32, specifier: *const u8) -> Option<Vec<u8>> {
    match property_id {
        FORMAT_INFO => Some(vec![0u8; ASBD_SIZE]),
        FORMAT_NAME => {
            let label = if !specifier.is_null() && specifier_size as usize >= ASBD_SIZE {
                let format = unsafe { Asbd::read(specifier) };
                match format.format {
                    LINEAR_PCM => "Linear PCM",
                    tag if tag == four(b"aac ") => "AAC",
                    tag if tag == four(b".mp3") => "MPEG Layer 3",
                    tag if tag == four(b"alac") => "Apple Lossless",
                    tag if tag == four(b"ima4") => "Apple IMA4",
                    _ => "Audio",
                }
            } else {
                "Linear PCM"
            };
            Some(string::make(label).to_ne_bytes().to_vec())
        }
        DECODE_FORMAT_IDS => {
            let ids = [
                LINEAR_PCM,
                four(b"ima4"),
                four(b"ulaw"),
                four(b"alaw"),
                four(b".mp3"),
                four(b"aac "),
                four(b"aach"),
                four(b"aacp"),
                four(b"alac"),
            ];
            Some(ids.iter().flat_map(|id| id.to_ne_bytes()).collect())
        }
        ENCODE_FORMAT_IDS => Some(LINEAR_PCM.to_ne_bytes().to_vec()),
        CHANNEL_LAYOUT_FOR_TAG if !specifier.is_null() && specifier_size >= 4 => {
            let tag = unsafe { *(specifier as *const u32) };
            let mut layout = vec![0u8; 32];
            layout[..4].copy_from_slice(&tag.to_ne_bytes());
            Some(layout)
        }
        CHANNEL_LAYOUT_FOR_BITMAP if !specifier.is_null() && specifier_size >= 4 => {
            let bitmap = unsafe { *(specifier as *const u32) };
            let mut layout = vec![0u8; 32];
            layout[..4].copy_from_slice(&0x0001_0000u32.to_ne_bytes());
            layout[4..8].copy_from_slice(&bitmap.to_ne_bytes());
            Some(layout)
        }
        TAG_FOR_CHANNEL_LAYOUT if !specifier.is_null() && specifier_size >= 4 => {
            let tag = unsafe { *(specifier as *const u32) };
            Some(tag.to_ne_bytes().to_vec())
        }
        NUMBER_OF_CHANNELS_FOR_LAYOUT if !specifier.is_null() && specifier_size >= 12 => {
            let tag = unsafe { *(specifier as *const u32) };
            let bitmap = unsafe { *(specifier.add(4) as *const u32) };
            let count = if tag == 0 {
                unsafe { *(specifier.add(8) as *const u32) }
            } else if tag == 0x0001_0000 {
                bitmap.count_ones()
            } else {
                tag & 0xFFFF
            };
            Some(count.to_ne_bytes().to_vec())
        }
        BITMAP_FOR_LAYOUT_TAG if !specifier.is_null() && specifier_size >= 4 => {
            let tag = unsafe { *(specifier as *const u32) };
            let channels = tag & 0xFFFF;
            let bitmap = match channels {
                1 => 4u32,
                2 => 3u32,
                count => (1u32.checked_shl(count).unwrap_or(0)).wrapping_sub(1),
            };
            Some(bitmap.to_ne_bytes().to_vec())
        }
        FORMAT_IS_EXTERNALLY_FRAMED | FORMAT_IS_VARIABLE_BIT_RATE if !specifier.is_null() && specifier_size >= 40 => {
            let format = unsafe { Asbd::read(specifier) };
            let flag = u32::from(format.format != LINEAR_PCM && format.bytes_per_packet == 0);
            Some(flag.to_ne_bytes().to_vec())
        }
        FORMAT_IS_HIGH_BIT_DEPTH if !specifier.is_null() && specifier_size >= 40 => {
            let format = unsafe { Asbd::read(specifier) };
            let flag = u32::from(format.bits > 16);
            Some(flag.to_ne_bytes().to_vec())
        }
        CHANNEL_LAYOUT_NAME | CHANNEL_LAYOUT_SIMPLE_NAME => {
            let name = if !specifier.is_null() && specifier_size >= 4 {
                match unsafe { *(specifier as *const u32) } & 0xFFFF {
                    1 => "Mono",
                    2 => "Stereo",
                    _ => "Multi-Channel",
                }
            } else {
                "Stereo"
            };
            Some(string::make(name).to_ne_bytes().to_vec())
        }
        _ => None,
    }
}

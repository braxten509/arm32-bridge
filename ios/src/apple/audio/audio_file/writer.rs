//! Writable `AudioFile` creation, byte/packet writing, user-data chunks, and property setters.
//!
//! Used by `audio_file::handles::register` to expose `AudioFileCreateWithURL`,
//! `AudioFileInitializeWithCallbacks`, `AudioFileOptimize`, `AudioFileWrite*`,
//! `AudioFile*UserData*`, and `AudioFileSetProperty`.
//!
//! Uses `audio_file`, `audio_file::{global_info, handles}`, `core_data::string`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: file-type constants, `WriteTarget` and `OpenFile` types, `register()`
//! and WAV/CAF serializers, and private C ABI entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::global_info;
use super::handles::{find_file, insert_file};
use super::{
    four, Asbd, Packet, Parsed, FILE_NOT_FOUND, FLAG_BIG_ENDIAN, FLAG_FLOAT, LPCM, NOT_OPEN, PARAMETER,
    UNSUPPORTED_DATA_FORMAT, UNSUPPORTED_FILE_TYPE, UNSUPPORTED_PROPERTY,
};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PACKET_DESCRIPTION_SIZE: usize = 16;
const WAVE_TYPE: u32 = four(b"WAVE");
const AIFF_TYPE: u32 = four(b"AIFF");
const AIFC_TYPE: u32 = four(b"AIFC");
const CAF_TYPE: u32 = four(b"caff");
const APPLE_MPEG4_TYPE: u32 = four(b"m4af");
const MP4_TYPE: u32 = four(b"mp4f");

const MAGIC_COOKIE_PROPERTY: u32 = four(b"mgic");
const CHANNEL_LAYOUT_PROPERTY: u32 = four(b"cmap");
const DATA_FORMAT_PROPERTY: u32 = four(b"dfmt");
const PACKET_TABLE_INFO_PROPERTY: u32 = four(b"pnfo");
const DEFER_SIZE_UPDATES_PROPERTY: u32 = four(b"dszu");

const ERASE_FILE_FLAG: u32 = 1;

type WriteProc = extern "C" fn(usize, i64, u32, *const u8, *mut u32) -> i32;
type SetSizeProc = extern "C" fn(usize, i64) -> i32;

/// Backing destination for a writable `AudioFileID`.
#[derive(Clone)]
pub(super) enum WriteTarget {
    FilePath(String),
    Callbacks {
        client_data: usize,
        write_proc: usize,
        set_size_proc: usize,
    },
}

/// Full mutable state of an open `AudioFileID` handle.
pub(super) struct OpenFile {
    pub(super) parsed: Parsed,
    pub(super) target: Option<WriteTarget>,
    pub(super) user_data: HashMap<u32, Vec<Vec<u8>>>,
    pub(super) defer_size_updates: bool,
    pub(super) dirty: bool,
    pub(super) revision: u64,
}

impl OpenFile {
    pub(super) fn read_only(parsed: Parsed) -> Self {
        OpenFile {
            parsed,
            target: None,
            user_data: HashMap::new(),
            defer_size_updates: false,
            dirty: false,
            revision: 0,
        }
    }

    pub(super) fn writable(file_type: u32, format: Asbd, target: WriteTarget) -> Self {
        let mut parsed = Parsed {
            file_type,
            format,
            ..Parsed::default()
        };
        if parsed.format.format == LPCM && parsed.format.frames_per_packet == 0 {
            parsed.format.frames_per_packet = 1;
        }
        OpenFile {
            parsed,
            target: Some(target),
            user_data: HashMap::new(),
            defer_size_updates: false,
            dirty: true,
            revision: 1,
        }
    }

    /// Snapshots target and serialized container bytes so I/O and callbacks run without locks held.
    pub(super) fn prepare_flush(&self) -> Option<(WriteTarget, Vec<u8>, u64)> {
        if !self.dirty {
            return None;
        }
        let target = self.target.as_ref()?.clone();
        Some((target, serialize_container(&self.parsed), self.revision))
    }

    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Executes a container write without holding any file-table or per-file locks.
pub(super) fn execute_flush(target: &WriteTarget, encoded: &[u8]) -> i32 {
    match target {
        WriteTarget::FilePath(path) => match std::fs::write(path, encoded) {
            Ok(()) => 0,
            Err(_) => FILE_NOT_FOUND,
        },
        WriteTarget::Callbacks {
            client_data,
            write_proc,
            set_size_proc,
        } => {
            if *write_proc == 0 {
                return PARAMETER;
            }
            if *set_size_proc != 0 {
                let set_size: SetSizeProc = unsafe { std::mem::transmute(*set_size_proc) };
                let size_status = set_size(*client_data, encoded.len() as i64);
                if size_status != 0 {
                    return size_status;
                }
            }
            let write: WriteProc = unsafe { std::mem::transmute(*write_proc) };
            let mut written = encoded.len() as u32;
            let status = write(*client_data, 0, encoded.len() as u32, encoded.as_ptr(), &mut written);
            if status != 0 {
                return status;
            }
            if (written as usize) < encoded.len() {
                return -34;
            }
            0
        }
    }
}

/// Flushes an open file handle without holding its mutex across I/O or client callbacks.
pub(super) fn flush_file(file: &Arc<Mutex<OpenFile>>) -> i32 {
    let snapshot = {
        let open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        open.prepare_flush()
    };
    let Some((target, encoded, revision)) = snapshot else {
        return 0;
    };
    let status = execute_flush(&target, &encoded);
    if status == 0 {
        let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if open.revision == revision {
            open.dirty = false;
        }
    }
    status
}

/// Registers the writable `AudioFile*`, user-data, and global-info C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioFileCreateWithURL", create_with_url as usize);
    registry.function("AudioFileInitializeWithCallbacks", initialize_with_callbacks as usize);
    registry.function("AudioFileOptimize", optimize as usize);
    registry.function("AudioFileWriteBytes", write_bytes as usize);
    registry.function("AudioFileWritePackets", write_packets as usize);
    registry.function("AudioFileCountUserData", count_user_data as usize);
    registry.function("AudioFileGetUserDataSize", get_user_data_size as usize);
    registry.function("AudioFileGetUserData", get_user_data as usize);
    registry.function("AudioFileSetUserData", set_user_data as usize);
    registry.function("AudioFileRemoveUserData", remove_user_data as usize);
    registry.function("AudioFileSetProperty", set_property as usize);
    global_info::register(registry);
}

/// Encodes `parsed` into a valid WAV or CAF byte stream.
pub(crate) fn serialize_container(parsed: &Parsed) -> Vec<u8> {
    if parsed.file_type == CAF_TYPE || parsed.format.format != LPCM {
        serialize_caf(parsed)
    } else {
        serialize_wav(parsed)
    }
}

fn serialize_wav(parsed: &Parsed) -> Vec<u8> {
    let channels = parsed.format.channels.max(1) as u16;
    let sample_rate = parsed.format.rate.max(1.0).round() as u32;
    let bits = parsed.format.bits.max(8) as u16;
    let block_align = channels * bits.div_ceil(8);
    let byte_rate = sample_rate.saturating_mul(block_align as u32);
    let format_tag: u16 = if parsed.format.flags & FLAG_FLOAT != 0 { 3 } else { 1 };
    let data_bytes = parsed.data.len() as u32;
    let mut out = Vec::with_capacity(44 + parsed.data.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&36u32.saturating_add(data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&format_tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.extend_from_slice(&parsed.data);
    out
}

fn serialize_caf(parsed: &Parsed) -> Vec<u8> {
    let mut out = Vec::with_capacity(96 + parsed.data.len());
    out.extend_from_slice(b"caff");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(b"desc");
    out.extend_from_slice(&32i64.to_be_bytes());
    out.extend_from_slice(&parsed.format.rate.to_be_bytes());
    out.extend_from_slice(&parsed.format.format.to_be_bytes());
    let mut caf_flags = 0u32;
    if parsed.format.flags & FLAG_FLOAT != 0 {
        caf_flags |= 1;
    }
    if parsed.format.flags & FLAG_BIG_ENDIAN == 0 && parsed.format.format == LPCM {
        caf_flags |= 2;
    }
    out.extend_from_slice(&caf_flags.to_be_bytes());
    out.extend_from_slice(&parsed.format.bytes_per_packet.to_be_bytes());
    out.extend_from_slice(&parsed.format.frames_per_packet.to_be_bytes());
    out.extend_from_slice(&parsed.format.channels.to_be_bytes());
    out.extend_from_slice(&parsed.format.bits.to_be_bytes());
    if !parsed.cookie.is_empty() {
        out.extend_from_slice(b"kuki");
        out.extend_from_slice(&(parsed.cookie.len() as i64).to_be_bytes());
        out.extend_from_slice(&parsed.cookie);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&((4 + parsed.data.len()) as i64).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&parsed.data);
    out
}

fn writable_type_supported(file_type: u32) -> bool {
    matches!(
        file_type,
        WAVE_TYPE | AIFF_TYPE | AIFC_TYPE | CAF_TYPE | APPLE_MPEG4_TYPE | MP4_TYPE
    )
}

fn validate_output_format(format: &Asbd) -> bool {
    format.channels > 0 && format.rate > 0.0 && (format.format != LPCM || format.bits > 0)
}

extern "C" fn create_with_url(
    url: Id,
    file_type: u32,
    format_pointer: *const u8,
    flags: u32,
    out_file: *mut usize,
) -> i32 {
    if url == 0 || format_pointer.is_null() || out_file.is_null() {
        return PARAMETER;
    }
    if !writable_type_supported(file_type) {
        return UNSUPPORTED_FILE_TYPE;
    }
    let format = unsafe { Asbd::read(format_pointer) };
    if !validate_output_format(&format) {
        return UNSUPPORTED_DATA_FORMAT;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    if path.is_empty() {
        return FILE_NOT_FOUND;
    }
    if flags & ERASE_FILE_FLAG == 0 && std::path::Path::new(&path).exists() {
        return -48;
    }
    let open = Arc::new(Mutex::new(OpenFile::writable(
        file_type,
        format,
        WriteTarget::FilePath(path),
    )));
    let flush_status = flush_file(&open);
    if flush_status != 0 {
        return flush_status;
    }
    let handle = insert_file(open);
    unsafe { *out_file = handle };
    0
}

extern "C" fn initialize_with_callbacks(
    client_data: usize,
    _read_proc: usize,
    write_proc: usize,
    _get_size_proc: usize,
    set_size_proc: usize,
    file_type: u32,
    format_pointer: *const u8,
    _flags: u32,
    out_file: *mut usize,
) -> i32 {
    if write_proc == 0 || format_pointer.is_null() || out_file.is_null() {
        return PARAMETER;
    }
    if !writable_type_supported(file_type) {
        return UNSUPPORTED_FILE_TYPE;
    }
    let format = unsafe { Asbd::read(format_pointer) };
    if !validate_output_format(&format) {
        return UNSUPPORTED_DATA_FORMAT;
    }
    let target = WriteTarget::Callbacks {
        client_data,
        write_proc,
        set_size_proc,
    };
    let open = Arc::new(Mutex::new(OpenFile::writable(file_type, format, target)));
    let flush_status = flush_file(&open);
    if flush_status != 0 {
        return flush_status;
    }
    let handle = insert_file(open);
    unsafe { *out_file = handle };
    0
}

extern "C" fn optimize(id: usize) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    flush_file(&file)
}

extern "C" fn write_bytes(
    id: usize,
    _use_cache: u8,
    starting_byte: i64,
    io_byte_count: *mut u32,
    buffer: *const u8,
) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if starting_byte < 0 || io_byte_count.is_null() || buffer.is_null() {
        return PARAMETER;
    }
    let count = unsafe { *io_byte_count } as usize;
    let slice = unsafe { std::slice::from_raw_parts(buffer, count) };
    let should_flush = {
        let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let start = starting_byte as usize;
        let end = start.saturating_add(count);
        if open.parsed.data.len() < end {
            open.parsed.data.resize(end, 0);
        }
        open.parsed.data[start..end].copy_from_slice(slice);
        open.mark_dirty();
        !open.defer_size_updates
    };
    if should_flush {
        return flush_file(&file);
    }
    0
}

extern "C" fn write_packets(
    id: usize,
    _use_cache: u8,
    byte_count: u32,
    descriptions: *const u8,
    starting_packet: i64,
    io_packet_count: *mut u32,
    buffer: *const u8,
) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if starting_packet < 0 || io_packet_count.is_null() || buffer.is_null() {
        return PARAMETER;
    }
    let packet_count = unsafe { *io_packet_count } as usize;
    let slice = unsafe { std::slice::from_raw_parts(buffer, byte_count as usize) };
    let should_flush = {
        let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let base_offset = if descriptions.is_null() && open.parsed.format.bytes_per_packet > 0 {
            (starting_packet as usize).saturating_mul(open.parsed.format.bytes_per_packet as usize)
        } else {
            open.parsed.data.len()
        };
        let end = base_offset.saturating_add(slice.len());
        if open.parsed.data.len() < end {
            open.parsed.data.resize(end, 0);
        }
        open.parsed.data[base_offset..end].copy_from_slice(slice);
        if !descriptions.is_null() {
            let start_index = starting_packet as usize;
            if open.parsed.packets.len() < start_index + packet_count {
                open.parsed.packets.resize(
                    start_index + packet_count,
                    Packet {
                        offset: 0,
                        size: 0,
                        frames: 0,
                    },
                );
            }
            for index in 0..packet_count {
                let entry = unsafe { descriptions.add(index * PACKET_DESCRIPTION_SIZE) };
                let relative_offset = unsafe { (entry as *const i64).read_unaligned() }.max(0) as usize;
                let frames = unsafe { (entry.add(8) as *const u32).read_unaligned() };
                let size = unsafe { (entry.add(12) as *const u32).read_unaligned() };
                open.parsed.packets[start_index + index] = Packet {
                    offset: base_offset.saturating_add(relative_offset),
                    size,
                    frames: if frames > 0 {
                        frames
                    } else {
                        open.parsed.format.frames_per_packet
                    },
                };
            }
        }
        open.mark_dirty();
        !open.defer_size_updates
    };
    if should_flush {
        return flush_file(&file);
    }
    0
}

extern "C" fn count_user_data(id: usize, user_data_id: u32, out_count: *mut u32) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if out_count.is_null() {
        return PARAMETER;
    }
    let open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let count = open.user_data.get(&user_data_id).map_or(0, Vec::len) as u32;
    unsafe { *out_count = count };
    0
}

extern "C" fn get_user_data_size(id: usize, user_data_id: u32, index: u32, out_size: *mut u32) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if out_size.is_null() {
        return PARAMETER;
    }
    let open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(item) = open
        .user_data
        .get(&user_data_id)
        .and_then(|list| list.get(index as usize))
    else {
        return UNSUPPORTED_PROPERTY;
    };
    unsafe { *out_size = item.len() as u32 };
    0
}

extern "C" fn get_user_data(id: usize, user_data_id: u32, index: u32, io_size: *mut u32, out_data: *mut u8) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER;
    }
    let open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(item) = open
        .user_data
        .get(&user_data_id)
        .and_then(|list| list.get(index as usize))
    else {
        return UNSUPPORTED_PROPERTY;
    };
    let copied = (unsafe { *io_size } as usize).min(item.len());
    unsafe {
        if copied > 0 {
            std::ptr::copy_nonoverlapping(item.as_ptr(), out_data, copied);
        }
        *io_size = copied as u32;
    }
    0
}

extern "C" fn set_user_data(id: usize, user_data_id: u32, index: u32, data_size: u32, data: *const u8) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if data_size > 0 && data.is_null() {
        return PARAMETER;
    }
    let payload = if data_size > 0 {
        unsafe { std::slice::from_raw_parts(data, data_size as usize) }.to_vec()
    } else {
        Vec::new()
    };
    let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let items = open.user_data.entry(user_data_id).or_default();
    let slot = index as usize;
    if slot < items.len() {
        items[slot] = payload;
    } else {
        items.push(payload);
    }
    open.mark_dirty();
    0
}

extern "C" fn remove_user_data(id: usize, user_data_id: u32, index: u32) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(items) = open.user_data.get_mut(&user_data_id) else {
        return UNSUPPORTED_PROPERTY;
    };
    if (index as usize) >= items.len() {
        return UNSUPPORTED_PROPERTY;
    }
    items.remove(index as usize);
    open.mark_dirty();
    0
}

extern "C" fn set_property(id: usize, property_id: u32, data_size: u32, data: *const u8) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    if data_size > 0 && data.is_null() {
        return PARAMETER;
    }
    let bytes = if data_size > 0 {
        unsafe { std::slice::from_raw_parts(data, data_size as usize) }
    } else {
        &[]
    };
    let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match property_id {
        MAGIC_COOKIE_PROPERTY => {
            open.parsed.cookie = bytes.to_vec();
            open.mark_dirty();
        }
        CHANNEL_LAYOUT_PROPERTY => {
            open.parsed.layout = bytes.to_vec();
            open.mark_dirty();
        }
        DATA_FORMAT_PROPERTY if bytes.len() >= 40 => {
            open.parsed.format = unsafe { Asbd::read(bytes.as_ptr()) };
            open.mark_dirty();
        }
        PACKET_TABLE_INFO_PROPERTY if bytes.len() >= 16 => {
            open.parsed.priming = i32::from_ne_bytes(bytes[8..12].try_into().unwrap()).max(0) as u32;
            open.parsed.remainder = i32::from_ne_bytes(bytes[12..16].try_into().unwrap()).max(0) as u32;
            open.mark_dirty();
        }
        DEFER_SIZE_UPDATES_PROPERTY if bytes.len() >= 4 => {
            open.defer_size_updates = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) != 0;
        }
        _ => return UNSUPPORTED_PROPERTY,
    }
    0
}

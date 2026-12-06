//! `AudioFileID` handle table, property queries, packet readers, and C ABI registration.
//!
//! Used by `audio_file` to expose `AudioFileOpen*`, `AudioFileClose`, `AudioFileGetProperty*`,
//! and `AudioFileRead*` to games, and by `audio_queue` tests for property inspection. Uses
//! `audio_file::parse`, `sound::four_cc`, `fw::string`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: callback typedefs and handle map, public packet reading and registration
//! functions, property serialization, and private C ABI entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::super::sound;
use super::writer::{self, OpenFile};
use super::{
    four, parse, Asbd, Parsed, ASBD_SIZE, BAD_PROPERTY_SIZE, END_OF_FILE, FILE_NOT_FOUND, INVALID_PACKET_OFFSET,
    NOT_OPEN, PARAMETER, UNSUPPORTED_PROPERTY,
};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

const MAX_CALLBACK_FILE_BYTES: i64 = 1 << 31;
const CALLBACK_CHUNK_BYTES: usize = 1 << 20;
const PACKET_DESCRIPTION_SIZE: usize = 16;
const FRAME_PACKET_TRANSLATION_SIZE: u32 = 20;

static FILES: Mutex<Option<HashMap<usize, Arc<Mutex<OpenFile>>>>> = Mutex::new(None);

type ReadProc = extern "C" fn(usize, i64, u32, *mut u8, *mut u32) -> i32;
type SizeProc = extern "C" fn(usize) -> i64;

/// Copies whole packets from `start`, as many as `packets` asks and `bytes` holds.
///
/// Returns `(bytes, packets)` copied into `out` and fills optional `AudioStreamPacketDescription`
/// entries in `descriptions`.
pub fn read_packets(
    parsed_file: &Parsed,
    start: i64,
    bytes: u32,
    packets: u32,
    descriptions: *mut u8,
    out: *mut u8,
) -> Result<(u32, u32), i32> {
    if start < 0 {
        return Err(INVALID_PACKET_OFFSET);
    }
    let constant = parsed_file.format.frames_per_packet != 0;
    let (mut used, mut count) = (0u32, 0u32);
    while count < packets {
        let Some(packet) = parsed_file.packet(start as u64 + count as u64) else {
            break;
        };
        if used + packet.size > bytes {
            if count == 0 {
                return Err(PARAMETER);
            }
            break;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                parsed_file.data.as_ptr().add(packet.offset),
                out.add(used as usize),
                packet.size as usize,
            );
            if !descriptions.is_null() {
                // AudioStreamPacketDescription { startOffset, variableFrames, size }
                let entry = descriptions.add(PACKET_DESCRIPTION_SIZE * count as usize);
                (entry as *mut i64).write_unaligned(used as i64);
                (entry.add(8) as *mut u32).write_unaligned(if constant { 0 } else { packet.frames });
                (entry.add(12) as *mut u32).write_unaligned(packet.size);
            }
        }
        used += packet.size;
        count += 1;
    }
    Ok((used, count))
}

/// Registers the `AudioFile*` C functions in the symbol table.
pub fn register(registry: &mut Registry) {
    registry.function("AudioFileOpenWithCallbacks", open_with_callbacks as usize);
    registry.function("AudioFileOpenURL", open_url as usize);
    registry.function("AudioFileClose", close as usize);
    registry.function("AudioFileGetPropertyInfo", get_property_info as usize);
    registry.function("AudioFileGetProperty", get_property as usize);
    registry.function("AudioFileReadPacketData", read_packet_data as usize);
    registry.function("AudioFileReadPackets", read_packets_old as usize);
    registry.function("AudioFileReadBytes", read_bytes as usize);
    writer::register(registry);
}

/// Returns the raw byte value of an `AudioFile` property by its four-character ID.
pub(crate) fn property(parsed_file: &Parsed, id: u32) -> Option<Vec<u8>> {
    let format = unsafe { std::slice::from_raw_parts(&parsed_file.format as *const Asbd as *const u8, ASBD_SIZE) };
    Some(match &id.to_be_bytes() {
        b"ffmt" => parsed_file.file_type.to_ne_bytes().to_vec(),
        b"dfmt" => format.to_vec(),
        b"flst" => [format, &parsed_file.layout_tag().to_ne_bytes(), &[0; 4]].concat(),
        b"mgic" if !parsed_file.cookie.is_empty() => parsed_file.cookie.clone(),
        b"cmap" if !parsed_file.layout.is_empty() => parsed_file.layout.clone(),
        b"bcnt" => (parsed_file.data.len() as u64).to_ne_bytes().to_vec(),
        b"pcnt" => parsed_file.packet_count().to_ne_bytes().to_vec(),
        b"psze" | b"pkub" => parsed_file.max_packet_size().to_ne_bytes().to_vec(),
        b"doff" => (parsed_file.data_offset as i64).to_ne_bytes().to_vec(),
        b"pnfo" => [
            (parsed_file.valid_frames() as i64).to_ne_bytes().as_slice(),
            &(parsed_file.priming as i32).to_ne_bytes(),
            &(parsed_file.remainder as i32).to_ne_bytes(),
        ]
        .concat(),
        b"edur" => (parsed_file.valid_frames() as f64 / parsed_file.format.rate.max(1.0))
            .to_ne_bytes()
            .to_vec(),
        b"brat" => parsed_file.bitrate().to_ne_bytes().to_vec(),
        b"optm" => 1u32.to_ne_bytes().to_vec(),
        _ => return None,
    })
}

pub(super) fn find_file(id: usize) -> Option<Arc<Mutex<OpenFile>>> {
    FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&id)
        .cloned()
}

pub(super) fn insert_file(open_file: Arc<Mutex<OpenFile>>) -> usize {
    let id = leak([0usize; 2]);
    FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, open_file);
    id
}

/// Clones the current format and audio payload of an open `AudioFileID` for `ExtAudioFileWrapAudioFileID`.
pub(crate) fn snapshot_file(id: usize) -> Option<(u32, Asbd, Vec<u8>)> {
    let file = find_file(id)?;
    let open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some((open.parsed.file_type, open.parsed.format, open.parsed.data.clone()))
}

/// Appends raw encoded audio bytes into a wrapped writable `AudioFileID` and flushes it.
pub(crate) fn append_bytes_to_file(id: usize, bytes: &[u8]) -> i32 {
    let Some(file) = find_file(id) else {
        return NOT_OPEN;
    };
    {
        let mut open = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        open.parsed.data.extend_from_slice(bytes);
        open.mark_dirty();
    }
    writer::flush_file(&file)
}

fn add(parsed: Parsed, out: *mut usize) -> i32 {
    let format = parsed.format;
    crate::log!(
        "AudioFile: opened a {} file: {} at {} Hz, {} channels, {} packets",
        sound::four_cc(parsed.file_type),
        sound::four_cc(format.format),
        format.rate,
        format.channels,
        parsed.packet_count()
    );
    let id = insert_file(Arc::new(Mutex::new(OpenFile::read_only(parsed))));
    unsafe { *out = id };
    0
}

fn opened(bytes: &[u8], out: *mut usize) -> i32 {
    if out.is_null() {
        return PARAMETER;
    }
    match parse(bytes) {
        Ok(parsed) => add(parsed, out),
        Err(error) => {
            crate::log!("AudioFile: can't open this sound ({})", sound::four_cc(error as u32));
            error
        }
    }
}

/// Whole-number properties a game asks for with a fixed size.
fn variable_size(id: u32) -> bool {
    matches!(&id.to_be_bytes(), b"mgic" | b"cmap" | b"flst")
}

/// `AudioFileOpenWithCallbacks(client, read, write, getSize, setSize, typeHint, *file)`.
extern "C" fn open_with_callbacks(
    client: usize,
    read: usize,
    _write: usize,
    get_size: usize,
    _set_size: usize,
    _hint: u32,
    out: *mut usize,
) -> i32 {
    if read == 0 || get_size == 0 {
        return PARAMETER;
    }
    let read: ReadProc = unsafe { std::mem::transmute(read) };
    let get_size: SizeProc = unsafe { std::mem::transmute(get_size) };
    // The memory grows with what the game really hands over, not with the
    // size it reports (which may be wrong).
    let size = get_size(client).clamp(0, MAX_CALLBACK_FILE_BYTES) as usize;
    let mut bytes = Vec::new();
    while bytes.len() < size {
        let at = bytes.len();
        let want = (size - at).min(CALLBACK_CHUNK_BYTES);
        bytes.resize(at + want, 0);
        let mut got = 0u32;
        let status = read(client, at as i64, want as u32, bytes[at..].as_mut_ptr(), &mut got);
        bytes.truncate(at + (got as usize).min(want));
        if got == 0 || (status != 0 && status != END_OF_FILE) {
            break;
        }
    }
    opened(&bytes, out)
}

/// `AudioFileOpenURL(url, permissions, typeHint, *file)`.
extern "C" fn open_url(url: Id, _permissions: i8, _hint: u32, out: *mut usize) -> i32 {
    if url == 0 {
        return PARAMETER;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    match std::fs::read(&path) {
        Ok(bytes) => opened(&bytes, out),
        Err(error) => {
            crate::log!("AudioFile: {path}: {error}");
            FILE_NOT_FOUND
        }
    }
}

extern "C" fn close(id: usize) -> i32 {
    let removed = FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|files| files.remove(&id));
    match removed {
        Some(open_file) => writer::flush_file(&open_file),
        None => NOT_OPEN,
    }
}

/// `AudioFileGetPropertyInfo(file, id, *size, *writable)`.
extern "C" fn get_property_info(id: usize, property_id: u32, size: *mut u32, writable: *mut u32) -> i32 {
    let Some(open_file) = find_file(id) else {
        return NOT_OPEN;
    };
    let guard = open_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(value) = property(&guard.parsed, property_id) else {
        return UNSUPPORTED_PROPERTY;
    };
    if !size.is_null() {
        unsafe { *size = value.len() as u32 };
    }
    if !writable.is_null() {
        let can_write = matches!(&property_id.to_be_bytes(), b"mgic" | b"cmap" | b"dfmt" | b"pnfo");
        unsafe { *writable = u32::from(can_write) };
    }
    0
}

/// `AudioFileGetProperty(file, id, *size, data)`.
extern "C" fn get_property(id: usize, property_id: u32, size: *mut u32, data: *mut u8) -> i32 {
    let Some(open_file) = find_file(id) else {
        return NOT_OPEN;
    };
    let guard = open_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let parsed_file = &guard.parsed;
    if size.is_null() || data.is_null() {
        return PARAMETER;
    }
    // Packet <-> frame and byte translations work on a struct the game fills in.
    match &property_id.to_be_bytes() {
        b"pkfr" | b"frpk" if unsafe { *size } >= FRAME_PACKET_TRANSLATION_SIZE => {
            // AudioFramePacketTranslation { frame, packet, frameOffsetInPacket }
            let frames_per_packet = parsed_file.format.frames_per_packet as i64;
            unsafe {
                let frame = data as *mut i64;
                let packet = data.add(8) as *mut i64;
                let offset = data.add(16) as *mut u32;
                if frames_per_packet > 0 {
                    if property_id == four(b"pkfr") {
                        *frame = (*packet).saturating_mul(frames_per_packet);
                    } else {
                        *packet = (*frame).max(0) / frames_per_packet;
                        *offset = ((*frame).max(0) % frames_per_packet) as u32;
                    }
                } else if property_id == four(b"pkfr") {
                    // Packets of different lengths: add up the ones before.
                    let count = (*packet).clamp(0, parsed_file.packets.len() as i64) as usize;
                    *frame = parsed_file.packets[..count]
                        .iter()
                        .map(|entry| entry.frames as i64)
                        .sum();
                } else {
                    let (mut start, mut index) = (0i64, 0usize);
                    while index < parsed_file.packets.len()
                        && start + parsed_file.packets[index].frames as i64 <= (*frame).max(0)
                    {
                        start += parsed_file.packets[index].frames as i64;
                        index += 1;
                    }
                    *packet = index as i64;
                    *offset = ((*frame).max(0) - start) as u32;
                }
            }
            return 0;
        }
        _ => {}
    }
    let Some(value) = property(parsed_file, property_id) else {
        return UNSUPPORTED_PROPERTY;
    };
    let room = unsafe { *size } as usize;
    if room < value.len() && !variable_size(property_id) {
        return BAD_PROPERTY_SIZE;
    }
    let copied = room.min(value.len());
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), data, copied);
        *size = copied as u32;
    }
    0
}

/// `AudioFileReadPacketData(file, useCache, *ioBytes, descriptions, start, *ioPackets, buffer)`.
extern "C" fn read_packet_data(
    id: usize,
    _cache: u8,
    bytes: *mut u32,
    descriptions: *mut u8,
    start: i64,
    packets: *mut u32,
    out: *mut u8,
) -> i32 {
    let Some(open_file) = find_file(id) else {
        return NOT_OPEN;
    };
    if bytes.is_null() || packets.is_null() || out.is_null() {
        return PARAMETER;
    }
    let guard = open_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match read_packets(
        &guard.parsed,
        start,
        unsafe { *bytes },
        unsafe { *packets },
        descriptions,
        out,
    ) {
        Ok((used, count)) => {
            unsafe {
                *bytes = used;
                *packets = count;
            }
            0
        }
        Err(error) => error,
    }
}

/// `AudioFileReadPackets(file, useCache, *outBytes, descriptions, start, *ioPackets, buffer)`.
///
/// The older form assumes the caller's buffer holds every requested packet.
extern "C" fn read_packets_old(
    id: usize,
    _cache: u8,
    bytes: *mut u32,
    descriptions: *mut u8,
    start: i64,
    packets: *mut u32,
    out: *mut u8,
) -> i32 {
    let Some(open_file) = find_file(id) else {
        return NOT_OPEN;
    };
    if packets.is_null() || out.is_null() {
        return PARAMETER;
    }
    let guard = open_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let room = unsafe { *packets }.saturating_mul(guard.parsed.max_packet_size());
    match read_packets(&guard.parsed, start, room, unsafe { *packets }, descriptions, out) {
        Ok((used, count)) => {
            unsafe {
                if !bytes.is_null() {
                    *bytes = used;
                }
                *packets = count;
            }
            0
        }
        Err(error) => error,
    }
}

/// `AudioFileReadBytes(file, useCache, start, *ioBytes, buffer)`: raw audio data.
extern "C" fn read_bytes(id: usize, _cache: u8, start: i64, bytes: *mut u32, out: *mut u8) -> i32 {
    let Some(open_file) = find_file(id) else {
        return NOT_OPEN;
    };
    if bytes.is_null() || out.is_null() || start < 0 {
        return PARAMETER;
    }
    let guard = open_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let parsed_file = &guard.parsed;
    let from = (start as usize).min(parsed_file.data.len());
    let count = (unsafe { *bytes } as usize).min(parsed_file.data.len() - from);
    unsafe {
        std::ptr::copy_nonoverlapping(parsed_file.data.as_ptr().add(from), out, count);
        *bytes = count as u32;
    }
    if count == 0 {
        END_OF_FILE
    } else {
        0
    }
}

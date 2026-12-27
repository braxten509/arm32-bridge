//! AudioToolbox `AudioFile` container parsing, format types, and handle registration.
//!
//! Used by `fw::register`, `audio_queue`, `extended_audio_file`, `sound`, and `media::video_assets`
//! to open WAV, AIFF/AIFC, CAF, MP3, ADTS (AAC), and MP4/M4A files and read their raw packets.
//! Uses `containers`, `streams`, `handles`, and `sound::four_cc`.
//!
//! Main parts, in order: submodules and re-exports, format/status constants, `Asbd`/`Packet`/`Parsed`
//! types, public format builders and parsers, and shared byte-reading helpers.

mod containers;
mod global_info;
mod handles;
mod mp4_pcm;
mod streams;
mod writer;

use std::io::Read;

pub(crate) use handles::{append_bytes_to_file, property, snapshot_file};
pub use handles::{read_packets, register};
pub use streams::{audio_specific_config, config_info, esds_cookie, mp3_frame_at};
pub(crate) use writer::serialize_container;

pub const LPCM: u32 = four(b"lpcm");
pub const FLAG_FLOAT: u32 = 0x1;
pub const FLAG_BIG_ENDIAN: u32 = 0x2;
pub const FLAG_SIGNED: u32 = 0x4;
pub const FLAG_PACKED: u32 = 0x8;
pub const FLAG_NON_INTERLEAVED: u32 = 0x20;

pub const UNSUPPORTED_PROPERTY: i32 = four(b"pty?") as i32;
pub(super) const BAD_PROPERTY_SIZE: i32 = four(b"!siz") as i32;
pub(super) const UNSUPPORTED_FILE_TYPE: i32 = four(b"typ?") as i32;
pub(super) const UNSUPPORTED_DATA_FORMAT: i32 = four(b"fmt?") as i32;
pub(super) const INVALID_FILE: i32 = four(b"dta?") as i32;
pub(super) const INVALID_PACKET_OFFSET: i32 = four(b"pck?") as i32;
pub(super) const NOT_OPEN: i32 = -38;
pub(super) const END_OF_FILE: i32 = -39;
pub(super) const FILE_NOT_FOUND: i32 = -43;
pub(super) const PARAMETER: i32 = -50;
pub(super) const ASBD_SIZE: usize = 40;

const MAX_CHANNELS: u32 = 64;
const MAX_SAMPLE_RATE: f64 = 1e7;

/// `AudioStreamBasicDescription`, matching iOS's 40-byte C layout.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Asbd {
    pub rate: f64,
    pub format: u32,
    pub flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels: u32,
    pub bits: u32,
    pub reserved: u32,
}

impl Asbd {
    pub unsafe fn read(pointer: *const u8) -> Asbd {
        (pointer as *const Asbd).read_unaligned()
    }
}

/// Byte span and frame count for one packet inside a parsed audio container.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Packet {
    pub offset: usize,
    pub size: u32,
    pub frames: u32,
}

/// An opened sound file: its container type, stream format, cookies, and audio packets.
#[derive(Clone, Default, Debug)]
pub struct Parsed {
    pub file_type: u32,
    pub format: Asbd,
    pub cookie: Vec<u8>,
    /// `AudioChannelLayout` in native byte order; empty when the file has none.
    pub layout: Vec<u8>,
    pub data: Vec<u8>,
    pub data_offset: u64,
    /// One entry per packet; empty when every packet has the format's fixed byte size.
    pub packets: Vec<Packet>,
    pub priming: u32,
    pub remainder: u32,
}

impl Parsed {
    pub fn packet_count(&self) -> u64 {
        if self.packets.is_empty() {
            self.data.len() as u64 / self.format.bytes_per_packet.max(1) as u64
        } else {
            self.packets.len() as u64
        }
    }

    pub fn packet(&self, index: u64) -> Option<Packet> {
        if self.packets.is_empty() {
            let size = self.format.bytes_per_packet;
            (index < self.packet_count()).then(|| Packet {
                offset: (index * size as u64) as usize,
                size,
                frames: self.format.frames_per_packet,
            })
        } else {
            self.packets.get(index as usize).copied()
        }
    }

    pub fn total_frames(&self) -> u64 {
        if self.packets.is_empty() || self.format.frames_per_packet != 0 {
            self.packet_count() * self.format.frames_per_packet as u64
        } else {
            self.packets.iter().map(|packet| packet.frames as u64).sum()
        }
    }

    pub fn valid_frames(&self) -> u64 {
        self.total_frames()
            .saturating_sub(self.priming as u64 + self.remainder as u64)
    }

    pub fn max_packet_size(&self) -> u32 {
        if self.packets.is_empty() {
            self.format.bytes_per_packet
        } else {
            self.packets.iter().map(|packet| packet.size).max().unwrap_or(0)
        }
    }

    pub(super) fn bitrate(&self) -> u32 {
        let seconds = self.total_frames() as f64 / self.format.rate.max(1.0);
        if seconds > 0.0 {
            (self.data.len() as f64 * 8.0 / seconds) as u32
        } else {
            0
        }
    }

    pub(super) fn layout_tag(&self) -> u32 {
        if self.layout.len() >= 4 {
            return u32::from_ne_bytes(self.layout[..4].try_into().unwrap());
        }
        match self.format.channels {
            1 => (100 << 16) | 1,
            2 => (101 << 16) | 2,
            count => (147 << 16) | count,
        }
    }
}

/// Encodes a four-character Apple tag in big-endian `u32` order.
pub const fn four(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

/// Builds a linear PCM `Asbd` with whole-byte packed samples.
pub fn pcm(rate: f64, channels: u32, bits: u32, float: bool, big_endian: bool) -> Asbd {
    let bytes = bits.div_ceil(8) * channels;
    let mut flags = FLAG_PACKED;
    if float {
        flags |= FLAG_FLOAT;
    } else if bits > 8 {
        flags |= FLAG_SIGNED;
    }
    if big_endian && bits > 8 {
        flags |= FLAG_BIG_ENDIAN;
    }
    Asbd {
        rate,
        format: LPCM,
        flags,
        bytes_per_packet: bytes,
        frames_per_packet: 1,
        bytes_per_frame: bytes,
        channels,
        bits,
        reserved: 0,
    }
}

/// Detects the container format of `bytes` and parses it without panicking on corrupt input.
pub fn parse(bytes: &[u8]) -> Result<Parsed, i32> {
    std::panic::catch_unwind(|| parse_checked(bytes)).unwrap_or_else(|_| {
        crate::log!("AudioFile: a damaged file could not be read");
        Err(INVALID_FILE)
    })
}

/// Parses an audio file on disk, streaming MP4 containers so only audio packets stay in memory.
pub fn parse_path(path: &str) -> Result<Parsed, i32> {
    let mut head = [0u8; 12];
    {
        let mut file = std::fs::File::open(path).map_err(|_| FILE_NOT_FOUND)?;
        file.read_exact(&mut head).map_err(|_| INVALID_FILE)?;
    }
    if &head[4..8] == b"ftyp" {
        return std::panic::catch_unwind(|| {
            let file = std::fs::File::open(path).map_err(|_| FILE_NOT_FOUND)?;
            let file_type = four(if &head[8..11] == b"M4A" { b"m4af" } else { b"mp4f" });
            match streams::parse_mp4_from(Box::new(file), file_type).and_then(checked) {
                Ok(parsed) => Ok(parsed),
                Err(_) => mp4_pcm::parse_mp4_pcm_path(path, file_type).and_then(checked),
            }
        })
        .unwrap_or(Err(INVALID_FILE));
    }
    parse(&std::fs::read(path).map_err(|_| FILE_NOT_FOUND)?)
}

pub(super) fn compressed(rate: f64, format: u32, channels: u32, bytes_per_packet: u32, frames_per_packet: u32) -> Asbd {
    Asbd {
        rate,
        format,
        flags: 0,
        bytes_per_packet,
        frames_per_packet,
        bytes_per_frame: 0,
        channels,
        bits: 0,
        reserved: 0,
    }
}

/// Refuses formats nothing can decode (zero channels, invalid rate, or zero-size PCM).
pub(super) fn checked(parsed: Parsed) -> Result<Parsed, i32> {
    let format = &parsed.format;
    if parsed.packet_count() == 0 && format.format == 0 {
        return Err(INVALID_FILE);
    }
    if format.channels == 0
        || format.channels > MAX_CHANNELS
        || !(format.rate > 0.0 && format.rate < MAX_SAMPLE_RATE)
        || (format.format == LPCM && (format.bits == 0 || format.bytes_per_frame == 0))
    {
        return Err(UNSUPPORTED_DATA_FORMAT);
    }
    Ok(parsed)
}

pub(super) fn read_be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub(super) fn read_be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

pub(super) fn read_be64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

pub(super) fn read_le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub(super) fn read_le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn parse_checked(bytes: &[u8]) -> Result<Parsed, i32> {
    let start = bytes.get(..12).ok_or(INVALID_FILE)?;
    let parsed = if &start[..4] == b"RIFF" && &start[8..12] == b"WAVE" {
        containers::parse_wav(bytes)
    } else if &start[..4] == b"FORM" && (&start[8..12] == b"AIFF" || &start[8..12] == b"AIFC") {
        containers::parse_aiff(bytes)
    } else if &start[..4] == b"caff" {
        containers::parse_caf(bytes)
    } else if &start[4..8] == b"ftyp" {
        streams::parse_mp4(bytes)
    } else if let Some(found) = streams::parse_adts(bytes) {
        Ok(found)
    } else {
        streams::parse_mp3(bytes)
    }?;
    checked(parsed)
}

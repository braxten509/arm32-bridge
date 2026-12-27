//! Compressed bitstream and MP4/M4A parsers plus MPEG-4 AAC configuration helpers.
//!
//! Used by `audio_file::parse`, `audio_file::parse_path`, and `audio_queue::decode` (which reuses
//! `audio_specific_config`, `config_info`, and `esds_cookie`). Uses `symphonia` for MP4 demuxing.
//!
//! Main parts, in order: codec lookup tables, `Mp3Frame` header type, public MPEG-4 AAC config
//! builders, MP3/ADTS/MP4 parsers, and private MP3 frame and LAME gapless-tag readers.

use super::{
    checked, compressed, four, mp4_pcm, read_be32, Asbd, Packet, Parsed, INVALID_FILE, UNSUPPORTED_DATA_FORMAT,
    UNSUPPORTED_FILE_TYPE,
};

const MPEG1_BITRATES: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const MPEG2_BITRATES: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
const AAC_SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
const MP3_SCAN_LIMIT: usize = 64 * 1024;
const LAME_DECODER_DELAY: u32 = 529;

struct Mp3Frame {
    length: usize,
    frames: u32,
    rate: u32,
    channels: u32,
    /// MPEG version and sample rate bits: the same for every frame of a stream.
    kind: u32,
    mpeg1: bool,
}

/// What one MP3 frame holds, for readers that take a stream apart as it arrives.
pub struct Mp3Header {
    /// Bytes of the whole frame, header included.
    pub length: usize,
    /// Sound frames it unpacks to.
    pub frames: u32,
    pub rate: u32,
    pub channels: u32,
}

/// The MP3 frame starting at the head of `bytes`, if one does.
pub fn mp3_frame_at(bytes: &[u8]) -> Option<Mp3Header> {
    mp3_frame(bytes, 0).map(|frame| Mp3Header {
        length: frame.length,
        frames: frame.frames,
        rate: frame.rate,
        channels: frame.channels,
    })
}

/// Builds a two-byte MPEG-4 `AudioSpecificConfig` for plain AAC.
pub fn audio_specific_config(object_type: u32, rate: u32, channels: u32) -> Vec<u8> {
    let index = AAC_SAMPLE_RATES
        .iter()
        .position(|&candidate| candidate == rate)
        .unwrap_or(4) as u32;
    let bits = (object_type << 11) | (index << 7) | (channels << 3);
    (bits as u16).to_be_bytes().to_vec()
}

/// Extracts `(object_type, core_sample_rate, channels)` from an `AudioSpecificConfig`.
pub fn config_info(config: &[u8]) -> Option<(u32, u32, u32)> {
    let bits = u64::from_be_bytes(
        config
            .iter()
            .copied()
            .chain(std::iter::repeat(0))
            .take(8)
            .collect::<Vec<_>>()
            .try_into()
            .ok()?,
    );
    if config.len() < 2 {
        return None;
    }
    let object_type = (bits >> 59) as u32;
    let index = ((bits >> 55) & 0xF) as usize;
    let (rate, rest) = if index == 15 {
        (((bits >> 31) & 0xFF_FFFF) as u32, 31)
    } else {
        (*AAC_SAMPLE_RATES.get(index)?, 55)
    };
    let channels = ((bits >> (rest - 4)) & 0xF) as u32;
    Some((object_type, rate, channels))
}

/// Wraps an `AudioSpecificConfig` inside an `esds`-style elementary stream descriptor cookie.
pub fn esds_cookie(config: &[u8]) -> Vec<u8> {
    let decoder_specific = [&[0x05, config.len() as u8][..], config].concat();
    let decoder_config = [
        &[
            0x04,
            (13 + decoder_specific.len()) as u8,
            0x40,
            0x15,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ][..],
        &decoder_specific,
    ]
    .concat();
    [
        &[0x03, (3 + decoder_config.len() + 3) as u8, 0, 0, 0][..],
        &decoder_config,
        &[0x06, 1, 2],
    ]
    .concat()
}

/// Parses an MP3 frame stream, skipping ID3v2 headers and recording LAME priming/remainder.
pub(super) fn parse_mp3(bytes: &[u8]) -> Result<Parsed, i32> {
    let mut at = 0;
    // ID3v2 tags (sizes are 7 bits a byte).
    while bytes.get(at..at + 3) == Some(b"ID3") && at + 10 <= bytes.len() {
        let size = bytes[at + 6..at + 10]
            .iter()
            .fold(0usize, |total, &byte| (total << 7) | (byte & 0x7F) as usize);
        at += 10 + size + if bytes[at + 5] & 0x10 != 0 { 10 } else { 0 };
    }
    // The first frame header followed by another of the same stream.
    let limit = (at + MP3_SCAN_LIMIT).min(bytes.len());
    let first = loop {
        if at >= limit {
            return Err(UNSUPPORTED_FILE_TYPE);
        }
        if let Some(frame) = mp3_frame(bytes, at) {
            match mp3_frame(bytes, at + frame.length) {
                Some(next) if next.kind == frame.kind => break frame,
                None if at + frame.length >= bytes.len() => break frame,
                _ => {}
            }
        }
        at += 1;
    };
    let mut parsed = Parsed {
        file_type: four(b"MPG3"),
        data_offset: at as u64,
        ..Parsed::default()
    };
    parsed.format = compressed(first.rate as f64, four(b".mp3"), first.channels, 0, first.frames);
    let mut gap = None;
    let mut index = 0;
    while at < bytes.len() {
        let Some(frame) = mp3_frame(bytes, at).filter(|candidate| candidate.kind == first.kind) else {
            at += 1;
            continue;
        };
        let end = (at + frame.length).min(bytes.len());
        if end - at < frame.length {
            break;
        }
        if index == 0 && is_info_frame(&bytes[at..end], &frame) {
            gap = lame_gap(&bytes[at..end], &frame);
        } else {
            parsed.packets.push(Packet {
                offset: parsed.data.len(),
                size: frame.length as u32,
                frames: frame.frames,
            });
            parsed.data.extend_from_slice(&bytes[at..end]);
        }
        index += 1;
        at = end;
    }
    if let Some((delay, padding)) = gap {
        // As iOS counts it: the encoder's delay plus the decoder's own 529 frames.
        parsed.priming = delay + LAME_DECODER_DELAY;
        parsed.remainder = padding.saturating_sub(LAME_DECODER_DELAY);
    }
    if parsed.packets.is_empty() {
        return Err(INVALID_FILE);
    }
    Ok(parsed)
}

/// Parses an ADTS AAC frame stream, returning `None` if `bytes` does not start with valid ADTS.
pub(super) fn parse_adts(bytes: &[u8]) -> Option<Parsed> {
    let mut at = 0;
    while bytes.get(at..at + 3) == Some(b"ID3") && at + 10 <= bytes.len() {
        let size = bytes[at + 6..at + 10]
            .iter()
            .fold(0usize, |total, &byte| (total << 7) | (byte & 0x7F) as usize);
        at += 10 + size;
    }
    let header = |offset: usize| -> Option<(usize, usize, u32, u32, u32, u32)> {
        let raw = bytes.get(offset..offset + 7)?;
        if raw[0] != 0xFF || raw[1] & 0xF6 != 0xF0 {
            return None;
        }
        let header_length = if raw[1] & 1 != 0 { 7 } else { 9 };
        let profile = (raw[2] >> 6) as u32;
        let rate_index = ((raw[2] >> 2) & 0xF) as usize;
        let channels = (((raw[2] & 1) << 2) | (raw[3] >> 6)) as u32;
        let length = (((raw[3] & 3) as usize) << 11) | ((raw[4] as usize) << 3) | (raw[5] >> 5) as usize;
        let blocks = (raw[6] & 3) as u32 + 1;
        let rate = *AAC_SAMPLE_RATES.get(rate_index)?;
        (length > header_length).then_some((header_length, length, profile + 1, rate, channels, blocks))
    };
    let (_, first_length, object_type, rate, channels, _) = header(at)?;
    // A second frame must follow straight on (or the file ends).
    if at + first_length < bytes.len() {
        header(at + first_length)?;
    }
    let mut parsed = Parsed {
        file_type: four(b"adts"),
        data_offset: at as u64,
        ..Parsed::default()
    };
    parsed.format = compressed(rate as f64, four(b"aac "), channels, 0, 1024);
    parsed.cookie = esds_cookie(&audio_specific_config(object_type, rate, channels));
    while let Some((header_length, length, _, _, _, blocks)) = header(at) {
        let end = at + length;
        if end > bytes.len() {
            break;
        }
        parsed.packets.push(Packet {
            offset: parsed.data.len(),
            size: (length - header_length) as u32,
            frames: 1024 * blocks,
        });
        parsed.data.extend_from_slice(&bytes[at + header_length..end]);
        at = end;
    }
    Some(parsed)
}

/// Parses an in-memory MP4/M4A buffer.
pub(super) fn parse_mp4(bytes: &[u8]) -> Result<Parsed, i32> {
    let file_type = four(if &bytes[8..11] == b"M4A" { b"m4af" } else { b"mp4f" });
    match parse_mp4_from(Box::new(std::io::Cursor::new(bytes.to_vec())), file_type).and_then(checked) {
        Ok(parsed) => Ok(parsed),
        Err(_) => mp4_pcm::parse_mp4_pcm_reader(&mut std::io::Cursor::new(bytes), bytes.len() as u64, file_type)
            .and_then(checked),
    }
}

/// Demuxes the first audio track of an ISO MP4/M4A stream into AAC, ALAC, or MP3 packets.
pub(super) fn parse_mp4_from(source: Box<dyn symphonia::core::io::MediaSource>, file_type: u32) -> Result<Parsed, i32> {
    use symphonia::core::codecs::{CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_MP3};
    use symphonia::core::formats::{FormatOptions, FormatReader};
    use symphonia::core::io::MediaSourceStream;

    let stream = MediaSourceStream::new(source, Default::default());
    let mut reader = symphonia::default::formats::IsoMp4Reader::try_new(
        stream,
        &FormatOptions {
            enable_gapless: false,
            ..Default::default()
        },
    )
    .map_err(|error| {
        crate::log!("AudioFile: MP4 file not readable ({error})");
        INVALID_FILE
    })?;
    // A movie's sound: its first track with a sample rate (not the picture).
    let track = reader
        .tracks()
        .iter()
        .find(|track| track.codec_params.sample_rate.is_some())
        .ok_or(INVALID_FILE)?
        .clone();
    let params = &track.codec_params;
    let rate = params.sample_rate.unwrap_or(44100);
    let channels = params.channels.map(|layout| layout.count() as u32).unwrap_or(2);
    let extra = params.extra_data.as_deref().unwrap_or(&[]).to_vec();
    let mut parsed = Parsed {
        file_type,
        ..Parsed::default()
    };
    let (format, frames) = if params.codec == CODEC_TYPE_AAC {
        // HE-AAC is decoded at its core (plain AAC) rate here, so it is
        // described that way.
        let (config, core_rate, channels) = match config_info(&extra) {
            Some((5 | 29, core, config_channels)) => {
                (audio_specific_config(2, core, config_channels), core, config_channels)
            }
            Some((_, core, config_channels)) => (
                extra.clone(),
                core,
                if config_channels == 0 {
                    channels
                } else {
                    config_channels
                },
            ),
            None => (audio_specific_config(2, rate, channels), rate, channels),
        };
        parsed.cookie = esds_cookie(&config);
        (compressed(core_rate as f64, four(b"aac "), channels, 0, 1024), 1024)
    } else if params.codec == CODEC_TYPE_ALAC {
        parsed.cookie = extra.clone();
        let frames = params.max_frames_per_packet.unwrap_or(4096) as u32;
        (
            Asbd {
                bits: params.bits_per_sample.unwrap_or(16),
                ..compressed(rate as f64, four(b"alac"), channels, 0, frames)
            },
            frames,
        )
    } else if params.codec == CODEC_TYPE_MP3 {
        (compressed(rate as f64, four(b".mp3"), channels, 0, 1152), 1152)
    } else {
        crate::log!("AudioFile: this MP4 sound format isn't supported");
        return Err(UNSUPPORTED_DATA_FORMAT);
    };
    parsed.format = format;
    while let Ok(packet) = reader.next_packet() {
        if packet.track_id() != track.id {
            continue;
        }
        let packet_frames = if packet.dur > 0 { packet.dur as u32 } else { frames };
        parsed.packets.push(Packet {
            offset: parsed.data.len(),
            size: packet.data.len() as u32,
            frames: packet_frames,
        });
        parsed.data.extend_from_slice(&packet.data);
    }
    // AAC packets decode to whole blocks even when the final sample duration is shorter.
    if parsed.format.format == four(b"aac ") {
        if let Some(last) = parsed.packets.last_mut() {
            parsed.remainder = frames.saturating_sub(last.frames);
            last.frames = last.frames.max(frames);
        }
    }
    // A shorter ALAC packet really does decode to fewer samples.
    if parsed.packets.iter().any(|packet| packet.frames != frames) {
        parsed.format.frames_per_packet = 0;
    }
    Ok(parsed)
}

fn mp3_frame(bytes: &[u8], at: usize) -> Option<Mp3Frame> {
    let header = read_be32(bytes, at)?;
    if header >> 21 != 0x7FF {
        return None;
    }
    let version = (header >> 19) & 3;
    let layer = (header >> 17) & 3;
    let bitrate_index = ((header >> 12) & 0xF) as usize;
    let rate_index = ((header >> 10) & 3) as usize;
    if version == 1 || layer != 1 || bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
        return None;
    }
    let mpeg1 = version == 3;
    let bitrate = if mpeg1 {
        MPEG1_BITRATES[bitrate_index]
    } else {
        MPEG2_BITRATES[bitrate_index]
    } * 1000;
    let rate = [44100, 48000, 32000][rate_index]
        >> match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
    let padding = ((header >> 9) & 1) as usize;
    let length = (if mpeg1 { 144 } else { 72 }) * bitrate as usize / rate as usize + padding;
    let channels = if (header >> 6) & 3 == 3 { 1 } else { 2 };
    Some(Mp3Frame {
        length,
        frames: if mpeg1 { 1152 } else { 576 },
        rate,
        channels,
        kind: header & 0x001E_0C00,
        mpeg1,
    })
}

/// Encoder delay and padding from a Xing/Info frame's LAME tag.
fn lame_gap(bytes: &[u8], frame: &Mp3Frame) -> Option<(u32, u32)> {
    let side = match (frame.mpeg1, frame.channels) {
        (true, 1) => 17,
        (true, _) => 32,
        (false, 1) => 9,
        (false, _) => 17,
    };
    let xing = 4 + side;
    let tag = bytes.get(xing..xing + 4)?;
    if tag != b"Xing" && tag != b"Info" {
        return None;
    }
    let flags = read_be32(bytes, xing + 4)?;
    let mut at = xing + 8;
    for (bit, size) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
        if flags & bit != 0 {
            at += size;
        }
    }
    let three = bytes.get(at + 21..at + 24)?;
    let delay = ((three[0] as u32) << 4) | (three[1] as u32 >> 4);
    let padding = (((three[1] & 0xF) as u32) << 8) | three[2] as u32;
    Some((delay, padding))
}

fn is_info_frame(bytes: &[u8], frame: &Mp3Frame) -> bool {
    let side = match (frame.mpeg1, frame.channels) {
        (true, 1) => 17,
        (true, _) => 32,
        (false, 1) => 9,
        (false, _) => 17,
    };
    matches!(bytes.get(4 + side..8 + side), Some(b"Xing") | Some(b"Info")) || bytes.get(36..40) == Some(b"VBRI")
}

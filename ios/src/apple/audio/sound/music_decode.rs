//! Audio file opening, packet decoding, and seeking shared by `AVAudioPlayer` and system sounds.
//!
//! Used by `sound::music_player` and `sound::system_sounds` to decode MP3, WAV, MP4/M4A, ADTS,
//! CAF, and AIFF streams into interleaved stereo floats. Uses `audio_file`, `audio_queue`,
//! `sound::four_cc`, and `symphonia`.
//!
//! Main parts, in order: `JOINED_FRAMES` constant, `Source` and `Opened` enums, opening/decoding/
//! seeking functions (`open`, `open_packets`, `decode_packet`, `seek_opened`), and private helpers.

use std::io::Read;
use std::sync::Arc;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use super::super::audio_file;
use super::super::audio_queue::Decoder as PacketDecoder;
use super::four_cc;

/// Frames decoded at a time from a container of fixed-size packets.
const JOINED_FRAMES: u64 = 4096;

/// Where a player's encoded audio originates.
#[derive(Clone)]
pub(in crate::apple::audio) enum Source {
    File(String),
    Bytes(Arc<Vec<u8>>),
}

// `Opened` is held once per active music player on the heap; keeping `Parsed` inline avoids double indirection.
#[allow(clippy::large_enum_variant)]
pub(in crate::apple::audio) enum Opened {
    /// Containers Symphonia decodes directly (MP3, WAV, MP4/M4A, ADTS).
    Read {
        reader: Box<dyn FormatReader>,
        decoder: Box<dyn Decoder>,
        track: u32,
    },
    /// Containers parsed through `audio_file` (CAF, AIFF) and decoded via `audio_queue::Decoder`.
    Packets {
        file: audio_file::Parsed,
        decoder: PacketDecoder,
        next: u64,
        skip: usize,
    },
}

/// Opens `source` via Symphonia or `audio_file` and returns `(opened, output_sample_rate)`.
pub(in crate::apple::audio) fn open(source: &Source) -> Result<(Opened, f64), String> {
    let mut head = [0u8; 12];
    match source {
        Source::File(path) => {
            let _ = std::fs::File::open(path).and_then(|mut file| file.read(&mut head));
        }
        Source::Bytes(bytes) => {
            let count = bytes.len().min(12);
            head[..count].copy_from_slice(&bytes[..count]);
        }
    }
    if audiofile_only(&head) {
        return open_packets(source, 0.0).map(|(opened, rate, _)| (opened, rate));
    }
    let media: Box<dyn MediaSource> = match source {
        Source::File(path) => Box::new(std::fs::File::open(path).map_err(|error| format!("{path}: {error}"))?),
        Source::Bytes(bytes) => Box::new(std::io::Cursor::new(bytes.as_ref().clone())),
    };
    let stream = MediaSourceStream::new(media, Default::default());
    let mut hint = Hint::new();
    if let Source::File(path) = source {
        if let Some(extension) = std::path::Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
        {
            hint.with_extension(extension);
        }
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|error| format!("not a sound file this layer reads ({error})"))?;
    let reader = probed.format;
    let track = reader.default_track().ok_or("no sound in the file")?;
    let rate = track.codec_params.sample_rate.unwrap_or(44100) as f64;
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|error| format!("can't decode it ({error})"))?;
    let track = track.id;
    Ok((Opened::Read { reader, decoder, track }, rate))
}

/// Opens a CAF or AIFF container through `audio_file` positioned at or just before `seconds`.
///
/// Returns `(opened, decoded_rate, actual_start_seconds)`.
pub(in crate::apple::audio) fn open_packets(source: &Source, seconds: f64) -> Result<(Opened, f64, f64), String> {
    let parsed = match source {
        Source::File(path) => audio_file::parse_path(path),
        Source::Bytes(bytes) => audio_file::parse(bytes),
    };
    let file = parsed.map_err(|status| {
        format!(
            "not a sound file this layer reads (AudioFile {})",
            four_cc(status as u32)
        )
    })?;
    let format = file.format;
    if !PacketDecoder::supported(&format) {
        return Err(format!("can't decode it (format {})", four_cc(format.format)));
    }
    // The rate sound comes out at (HE-AAC's core rate): seen on the first packet.
    let mut first = PacketDecoder::new(&format, &file.cookie)?;
    if let Some(packet) = file.packet(0) {
        first.decode(
            file.data
                .get(packet.offset..packet.offset + packet.size as usize)
                .unwrap_or(&[]),
            packet.frames,
            &mut Vec::new(),
        );
    }
    let rate = first.rate;
    let decoder = PacketDecoder::new(&format, &file.cookie)?;
    // File frames to skip: the priming, then the time asked for.
    let wanted = file.priming as u64 + (seconds.max(0.0) * format.rate) as u64;
    let (mut next, mut at) = (0u64, 0u64);
    while let Some(packet) = file.packet(next) {
        if at + packet.frames as u64 > wanted {
            break;
        }
        at += packet.frames as u64;
        next += 1;
    }
    let skip = (file.priming as u64).saturating_sub(at);
    let actual = at.saturating_sub(file.priming as u64) as f64 / format.rate;
    let skip = (skip as f64 * rate / format.rate) as usize;
    Ok((
        Opened::Packets {
            file,
            decoder,
            next,
            skip,
        },
        rate,
        actual,
    ))
}

/// Decodes the next packet as interleaved stereo floats, returning `None` at end of file.
pub(in crate::apple::audio) fn decode_packet(opened: &mut Opened) -> Option<Vec<f32>> {
    match opened {
        Opened::Read { reader, decoder, track } => loop {
            let packet = reader.next_packet().ok()?;
            if packet.track_id() != *track {
                continue;
            }
            let Ok(decoded) = decoder.decode(&packet) else {
                continue;
            };
            let spec = *decoded.spec();
            let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            samples.copy_interleaved_ref(decoded);
            return Some(stereo(samples.samples(), spec.channels.count()));
        },
        Opened::Packets {
            file,
            decoder,
            next,
            skip,
        } => {
            let first = file.packet(*next)?;
            let mut count = 1;
            if file.packets.is_empty() && decoder.joins_packets() {
                count = (JOINED_FRAMES / first.frames.max(1) as u64)
                    .max(1)
                    .min(file.packet_count() - *next);
            }
            let size = first.size as usize * count as usize;
            // The table may claim more than the file holds: decode what is
            // there; only a missing packet is the end of the sound.
            let bytes = file
                .data
                .get(first.offset..first.offset.saturating_add(size))
                .unwrap_or(&[]);
            *next += count;
            let mut samples = Vec::new();
            decoder.decode(bytes, first.frames * count as u32, &mut samples);
            let mut out = stereo(&samples, file.format.channels as usize);
            let dropped = (*skip * 2).min(out.len());
            out.drain(..dropped);
            *skip -= dropped / 2;
            Some(out)
        }
    }
}

/// Seeks `opened` to or just before `seconds`, returning the actual timestamp or `None`.
pub(in crate::apple::audio) fn seek_opened(
    opened: &mut Opened,
    source: &Source,
    seconds: f64,
    rate: f64,
) -> Option<f64> {
    match opened {
        Opened::Read { reader, decoder, track } => {
            let to = SeekTo::Time {
                time: symphonia::core::units::Time::from(seconds),
                track_id: Some(*track),
            };
            let seeked = reader.seek(SeekMode::Coarse, to).ok()?;
            decoder.reset();
            // A track counts in units of its own, often but not always one frame.
            let own_track = reader.tracks().iter().find(|known| known.id == *track);
            let base = own_track.and_then(|known| known.codec_params.time_base);
            Some(match base {
                Some(base) => {
                    let time = base.calc_time(seeked.actual_ts);
                    time.seconds as f64 + time.frac
                }
                None => seeked.actual_ts as f64 / rate,
            })
        }
        Opened::Packets { .. } => {
            let (fresh, _, actual) = open_packets(source, seconds).ok()?;
            *opened = fresh;
            Some(actual)
        }
    }
}

/// Reports container headers handled only by `audio_file` (CAF and AIFF/AIFC).
fn audiofile_only(head: &[u8]) -> bool {
    head.starts_with(b"caff")
        || (head.starts_with(b"FORM") && head.get(8..12).is_some_and(|kind| kind == b"AIFF" || kind == b"AIFC"))
}

/// Converts interleaved samples of `channels` channels into stereo (doubling mono).
fn stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    let channels = channels.max(1);
    let mut out = Vec::with_capacity(samples.len() / channels * 2);
    for frame in samples.chunks_exact(channels) {
        out.push(frame[0]);
        out.push(if channels > 1 { frame[1] } else { frame[0] });
    }
    out
}

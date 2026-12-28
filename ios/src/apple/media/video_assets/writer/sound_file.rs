//! A recording's sound alone in an MPEG-4 file, written while it is recorded: AAC, or Apple Lossless.
//!
//! Used by `media::recording::sound_file`. Uses `super::movie` for the file and
//! `video_toolbox::sound_encoder` for the phone's AAC encoder; a PC build has none and says so. Apple
//! Lossless packets come ready from the recorder.
//!
//! Main parts, in order: `PacketFile` with its packets and saving, then `AacFile`, which makes its own.

use super::movie::{Media, Movie, Packet};
use crate::apple::media::video_toolbox::sound_encoder::{decoder_setup, SoundEncoder, SoundSettings, PACKET_FRAMES};

const UPRIGHT: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// The bytes of Apple Lossless's setup for one or two channels.
const LOSSLESS_SETUP: usize = 24;

/// A file of one sound track in packets.
pub(crate) struct PacketFile {
    movie: Movie,
    rate: u32,
    /// Frames of the packets written.
    written: u64,
    /// Packets made and not in the file yet, each with its frames.
    waiting: Vec<(Vec<u8>, u32)>,
}

impl PacketFile {
    /// A new file for this track; the file may not be there yet.
    fn create(path: &str, media: Media, rate: u32) -> Result<PacketFile, String> {
        let mut movie = Movie::create(path, false).map_err(|problem| problem.to_string())?;
        movie.add_track(media, UPRIGHT, "und", None);
        // A file that holds nothing yet is already a whole one.
        movie.save().map_err(|problem| problem.to_string())?;
        Ok(PacketFile {
            movie,
            rate,
            written: 0,
            waiting: Vec::new(),
        })
    }

    /// A new Apple Lossless file, with the setup bytes its decoder needs.
    pub(crate) fn lossless(path: &str, rate: u32, channels: u16, cookie: &[u8]) -> Result<PacketFile, String> {
        if cookie.len() != LOSSLESS_SETUP {
            return Err("this is no Apple Lossless setup".into());
        }
        let media = Media::Alac {
            rate,
            channels,
            cookie: cookie.to_vec(),
        };
        PacketFile::create(path, media, rate)
    }

    /// Takes a packet of `frames` frames; it is in the file from the next `save`.
    pub(crate) fn add(&mut self, packet: Vec<u8>, frames: u32) {
        self.waiting.push((packet, frames));
    }

    /// Puts the packets taken so far into the file and writes its tables again.
    pub(crate) fn save(&mut self) -> Result<(), String> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        for (data, frames) in std::mem::take(&mut self.waiting) {
            let start = self.written as f64 / f64::from(self.rate);
            self.written += u64::from(frames);
            let sample = Packet {
                data: &data,
                present: start,
                decode: start,
                duration: f64::from(frames) / f64::from(self.rate),
                explicit_duration: true,
                key: true,
            };
            self.movie.append(0, &sample).map_err(|problem| problem.to_string())?;
        }
        self.movie.save().map_err(|problem| problem.to_string())
    }
}

pub(crate) struct AacFile {
    file: PacketFile,
    encoder: SoundEncoder,
}

impl AacFile {
    /// A new file for interleaved sound of this shape; the file may not be there yet.
    pub(crate) fn create(path: &str, rate: u32, channels: u16, bit_rate: u32) -> Result<AacFile, String> {
        let setup =
            decoder_setup(rate, channels).ok_or_else(|| format!("AAC holds no {channels} channels at {rate} Hz"))?;
        let settings = SoundSettings {
            rate,
            channels,
            bit_rate,
        };
        let encoder = SoundEncoder::new(settings)?;
        let media = Media::Aac {
            rate,
            channels,
            setup,
            channel_layout: Vec::new(),
        };
        Ok(AacFile {
            file: PacketFile::create(path, media, rate)?,
            encoder,
        })
    }

    pub(crate) fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|&value| ((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
            .collect();
        let packets = self.encoder.encode(&bytes)?;
        self.keep(packets);
        Ok(())
    }

    /// Puts the packets made so far into the file.
    pub(crate) fn save(&mut self) -> Result<(), String> {
        self.file.save()
    }

    /// Writes what is still inside the encoder and the movie's last tables.
    pub(crate) fn finish(mut self) -> Result<(), String> {
        let packets = self.encoder.finish()?;
        self.keep(packets);
        self.file.save()
    }

    fn keep(&mut self, packets: Vec<Vec<u8>>) {
        for packet in packets {
            self.file.add(packet, PACKET_FRAMES as u32);
        }
    }
}

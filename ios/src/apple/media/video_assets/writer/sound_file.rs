//! A recording's sound alone, as AAC in an MPEG-4 file, written while it is recorded.
//!
//! Used by `media::recording::sound_file`. Uses `super::movie` for the file and
//! `video_toolbox::sound_encoder` for the phone's AAC encoder; a PC build has none and says so.
//!
//! Main parts, in order: `AacFile` with making, writing, saving and finishing.

use super::movie::{Media, Movie, Packet};
use crate::apple::media::video_toolbox::sound_encoder::{decoder_setup, SoundEncoder, SoundSettings, PACKET_FRAMES};

const UPRIGHT: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub(crate) struct AacFile {
    movie: Movie,
    encoder: SoundEncoder,
    rate: u32,
    /// Frames of the packets written.
    written: u64,
    /// Packets made and not in the file yet.
    waiting: Vec<Vec<u8>>,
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
        let mut movie = Movie::create(path, false).map_err(|problem| problem.to_string())?;
        let media = Media::Aac {
            rate,
            channels,
            setup,
            channel_layout: Vec::new(),
        };
        movie.add_track(media, UPRIGHT, "und", None);
        // A file that holds nothing yet is already a whole one.
        movie.save().map_err(|problem| problem.to_string())?;
        Ok(AacFile {
            movie,
            encoder,
            rate,
            written: 0,
            waiting: Vec::new(),
        })
    }

    pub(crate) fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|&value| ((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
            .collect();
        let packets = self.encoder.encode(&bytes)?;
        self.waiting.extend(packets);
        Ok(())
    }

    /// Puts the packets made so far into the file and writes its tables again.
    pub(crate) fn save(&mut self) -> Result<(), String> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        for packet in std::mem::take(&mut self.waiting) {
            self.append(&packet)?;
        }
        self.movie.save().map_err(|problem| problem.to_string())
    }

    /// Writes what is still inside the encoder and the movie's last tables.
    pub(crate) fn finish(mut self) -> Result<(), String> {
        let packets = self.encoder.finish()?;
        self.waiting.extend(packets);
        self.save()
    }

    fn append(&mut self, packet: &[u8]) -> Result<(), String> {
        let start = self.written as f64 / f64::from(self.rate);
        self.written += PACKET_FRAMES as u64;
        let sample = Packet {
            data: packet,
            present: start,
            decode: start,
            duration: PACKET_FRAMES as f64 / f64::from(self.rate),
            explicit_duration: true,
            key: true,
        };
        self.movie.append(0, &sample).map_err(|problem| problem.to_string())
    }
}

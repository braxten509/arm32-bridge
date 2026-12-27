//! The sound of a movie being written: turned into what the program asked for, or passed on as it is.
//!
//! Used by `super::inputs`, which holds one `SoundTrack` for each sound input. Uses `super::{encoding, movie}`,
//! `crate::apple::audio::{audio_file, audio_queue, resample}` for plain samples and
//! `crate::apple::media::video_toolbox::sound_encoder` for AAC.
//!
//! Main parts, in order: what is asked for, a sample buffer's sound, `Rate` changing, and `SoundTrack`.

use super::encoding::dictionary_number;
use super::movie::{Media, Movie, Packet};
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::audio::{audio_queue, resample};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple::media::video_toolbox::sound_encoder::{decoder_setup, SoundEncoder, SoundSettings, PACKET_FRAMES};
use crate::apple_objects::runtime::Id;

pub(super) const AUDIO_FORMAT_AAC: u32 = u32::from_be_bytes(*b"aac ");
pub(super) const DEFAULT_AUDIO_RATE: u32 = 44_100;
pub(super) const DEFAULT_AUDIO_CHANNELS: u16 = 2;
const MOST_CHANNELS: u32 = 8;
const USUAL_BITS_PER_CHANNEL: u32 = 64_000;
/// A hole in the sound longer than this share of a second is filled with silence.
const LEAST_HOLE: f64 = 0.05;

/// The kind of sound the settings ask for.
#[derive(Clone, Copy, PartialEq)]
enum Wanted {
    /// No settings: the samples go into the file as they come.
    AsItComes,
    Plain,
    Aac,
    Other(u32),
}

/// The sound of one sample buffer.
struct Given {
    bytes: Vec<u8>,
    /// The size of each packet, or one for all, or none.
    sizes: Vec<usize>,
    format: Asbd,
    start: f64,
    duration: f64,
}

impl Given {
    fn of(sample: Id, usual: Asbd) -> Option<Given> {
        let (bytes, start, duration, description) = read_sample_packet(sample)?;
        let seconds = |time: CmTime| {
            if time.is_numeric() {
                time.seconds().max(0.0)
            } else {
                0.0
            }
        };
        let own = core_video::with_sample_ref(sample, |entry| {
            (entry.format.as_deref().copied(), entry.sample_sizes.clone())
        });
        let (own, sizes) = own.unwrap_or_default();
        let format = own.or_else(|| {
            let description = match description {
                0 => core_video::sample_format_description(sample),
                given => given,
            };
            core_video::with_part_ref(description, |part| part.format.as_deref().copied()).flatten()
        });
        Some(Given {
            bytes,
            sizes,
            format: format.unwrap_or(usual),
            start: seconds(start),
            duration: seconds(duration),
        })
    }

    /// The packets of packed sound, one by one.
    fn packets(&self) -> Vec<&[u8]> {
        let mut rest = self.bytes.as_slice();
        let mut packets = Vec::new();
        let mut sizes = self.sizes.iter().copied();
        let same = (self.sizes.len() == 1).then(|| self.sizes[0]);
        while !rest.is_empty() {
            let size = same.or_else(|| sizes.next()).unwrap_or(rest.len());
            if size == 0 {
                continue;
            }
            let (packet, after) = rest.split_at(size.min(rest.len()));
            packets.push(packet);
            rest = after;
        }
        packets
    }
}

/// The same samples with another number of channels: one is copied to all, all are mixed into one.
fn with_channels(samples: Vec<f32>, from: usize, to: usize) -> Vec<f32> {
    if from == to {
        return samples;
    }
    let frames = samples.chunks_exact(from);
    match (from, to) {
        (_, 1) => frames.map(|frame| frame.iter().sum::<f32>() / from as f32).collect(),
        (1, _) => samples.iter().flat_map(|&one| std::iter::repeat_n(one, to)).collect(),
        _ => frames
            .flat_map(|frame| (0..to).map(|channel| frame.get(channel).copied().unwrap_or(0.0)))
            .collect(),
    }
}

/// Reads a stream of sound at another rate, keeping what the filter still needs between two calls.
struct Rate {
    channels: usize,
    /// Given frames for each one made.
    step: f64,
    kept: Vec<f32>,
    /// The next place to read, in frames from the start of `kept`.
    place: f64,
}

impl Rate {
    fn new(from: f64, to: f64, channels: usize) -> Rate {
        let step = from / to;
        let before = resample::reach(step);
        Rate {
            channels,
            step,
            kept: vec![0.0; before * channels],
            place: before as f64,
        }
    }

    fn read(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.step == 1.0 {
            return samples.to_vec();
        }
        self.kept.extend_from_slice(samples);
        let reach = resample::reach(self.step);
        let (kept, channels) = (&self.kept, self.channels);
        let have = kept.len() / channels;
        let mut made = Vec::new();
        while self.place + (reach as f64) < have as f64 {
            for left in (0..channels).step_by(2) {
                let right = (left + 1).min(channels - 1);
                let frame = |at: isize| match usize::try_from(at) {
                    Ok(at) if at < have => (kept[at * channels + left], kept[at * channels + right]),
                    _ => (0.0, 0.0),
                };
                let pair = resample::read(self.place, self.step, frame);
                made.push(pair.0);
                if right > left {
                    made.push(pair.1);
                }
            }
            self.place += self.step;
        }
        let old = (self.place as usize).saturating_sub(reach);
        self.kept.drain(..old * channels);
        self.place -= old as f64;
        made
    }

    /// The last frames, which waited for ones after them.
    fn finish(&mut self) -> Vec<f32> {
        if self.step == 1.0 {
            return Vec::new();
        }
        let silence = vec![0.0; resample::reach(self.step) * self.channels];
        self.read(&silence)
    }
}

/// What turns plain samples into the file's.
struct Maker {
    given: Asbd,
    target: Asbd,
    rate: Rate,
    encoder: Option<SoundEncoder>,
    /// When the first sample was, and the given and made frames since.
    start: f64,
    given_frames: u64,
    made_frames: u64,
}

impl Maker {
    /// Writes interleaved samples of the given rate and channels.
    fn write(&mut self, samples: Vec<f32>, to: &mut Place) -> Result<(), String> {
        let (from, channels) = (self.given.channels as usize, self.target.channels as usize);
        self.given_frames += (samples.len() / from) as u64;
        let made = self.rate.read(&with_channels(samples, from, channels));
        self.write_made(&made, to)
    }

    fn write_made(&mut self, made: &[f32], to: &mut Place) -> Result<(), String> {
        if made.is_empty() {
            return Ok(());
        }
        let mut bytes = vec![0; made.len() * 2];
        audio_queue::write_pcm(made, &self.target, &mut bytes);
        match &mut self.encoder {
            Some(encoder) => {
                let packets = encoder.encode(&bytes)?;
                self.append_packets(&packets, to)
            }
            None => {
                let frames = made.len() / self.target.channels as usize;
                self.append(&bytes, frames, to)
            }
        }
    }

    fn append_packets(&mut self, packets: &[Vec<u8>], to: &mut Place) -> Result<(), String> {
        packets
            .iter()
            .try_for_each(|packet| self.append(packet, PACKET_FRAMES, to))
    }

    fn append(&mut self, data: &[u8], frames: usize, to: &mut Place) -> Result<(), String> {
        let start = self.start + self.made_frames as f64 / self.target.rate;
        self.made_frames += frames as u64;
        to.append(data, start, frames as f64 / self.target.rate)
    }

    /// Silence up to `start`, when the program left a hole.
    fn fill_hole(&mut self, start: f64, to: &mut Place) -> Result<(), String> {
        let second = self.given.rate.max(1.0);
        loop {
            let hole = start - self.start - self.given_frames as f64 / second;
            if hole < LEAST_HOLE {
                return Ok(());
            }
            let frames = (hole.min(1.0) * second).ceil() as usize;
            self.write(vec![0.0; frames * self.given.channels as usize], to)?;
        }
    }

    fn finish(&mut self, to: &mut Place) -> Result<(), String> {
        let last = self.rate.finish();
        self.write_made(&last, to)?;
        let Some(encoder) = &mut self.encoder else {
            return Ok(());
        };
        let packets = encoder.finish()?;
        self.append_packets(&packets, to)
    }
}

/// Where in the movie the sound goes.
pub(super) struct Place<'a> {
    pub(super) movie: &'a mut Movie,
    pub(super) track: usize,
    pub(super) session_start: Option<f64>,
}

impl Place<'_> {
    fn append(&mut self, data: &[u8], start: f64, duration: f64) -> Result<(), String> {
        let start = (start - self.session_start.unwrap_or(0.0)).max(0.0);
        let packet = Packet {
            data,
            present: start,
            decode: start,
            duration,
            key: true,
        };
        self.movie
            .append(self.track, &packet)
            .map_err(|error| format!("Cannot write audio sample: {error}"))
    }

    /// Says what the track holds, once the first sample has told it.
    fn describe(&mut self, media: Media, rate: u32) {
        if let Some(track) = self.movie.tracks.get_mut(self.track) {
            track.media = media;
            track.scale = rate.max(1);
        }
    }
}

fn aac_media(rate: u32, channels: u16) -> Result<Media, String> {
    let setup = decoder_setup(rate, channels)
        .ok_or_else(|| format!("AAC has no way to hold {channels} channels at {rate} Hz"))?;
    Ok(Media::Aac { rate, channels, setup })
}

/// A sound input's settings and what it has under way.
pub(super) struct SoundTrack {
    wanted: Wanted,
    rate: Option<u32>,
    channels: Option<u16>,
    bit_rate: Option<u32>,
    maker: Option<Maker>,
}

impl SoundTrack {
    pub(super) fn new(settings: Id) -> SoundTrack {
        let number = |key: &str| dictionary_number(settings, key).filter(|&value| value > 0.0);
        let wanted = match number("AVFormatIDKey").map(|format| format as u32) {
            _ if settings == 0 => Wanted::AsItComes,
            None | Some(audio_file::LPCM) => Wanted::Plain,
            Some(AUDIO_FORMAT_AAC) => Wanted::Aac,
            Some(other) => Wanted::Other(other),
        };
        SoundTrack {
            wanted,
            rate: number("AVSampleRateKey").map(|rate| rate.round() as u32),
            channels: number("AVNumberOfChannelsKey").map(|count| (count as u32).min(MOST_CHANNELS) as u16),
            bit_rate: number("AVEncoderBitRateKey").map(|bits| bits as u32),
            maker: None,
        }
    }

    /// What the track is said to hold before its first sample.
    pub(super) fn first_media(&self) -> Media {
        Media::Pcm {
            rate: self.rate.unwrap_or(DEFAULT_AUDIO_RATE),
            channels: self.channels.unwrap_or(DEFAULT_AUDIO_CHANNELS),
        }
    }

    /// Writes a sample buffer's sound.
    pub(super) fn append(&mut self, sample: Id, to: &mut Place) -> Result<(), String> {
        let (rate, channels) = (
            self.rate.unwrap_or(DEFAULT_AUDIO_RATE),
            self.channels.unwrap_or(DEFAULT_AUDIO_CHANNELS),
        );
        let usual = audio_file::pcm(f64::from(rate), u32::from(channels), 16, false, false);
        let given = Given::of(sample, usual).ok_or("the sample buffer holds no sound")?;
        if let Wanted::Other(format) = self.wanted {
            let name = String::from_utf8_lossy(&format.to_be_bytes()).into_owned();
            return Err(format!("sound can't be encoded as '{name}'"));
        }
        if given.format.format != audio_file::LPCM {
            return self.pass_on(&given, to);
        }
        if !audio_queue::pcm_supported(&given.format) || !(1..=MOST_CHANNELS).contains(&given.format.channels) {
            return Err("these plain samples can't be read".into());
        }
        let mut samples = Vec::new();
        audio_queue::read_pcm(&given.bytes, &given.format, &mut samples);
        if self.maker.is_none() {
            self.maker = Some(self.start(&given, to)?);
        }
        let Some(maker) = &mut self.maker else {
            return Ok(());
        };
        if (maker.given.rate, maker.given.channels) != (given.format.rate, given.format.channels) {
            return Err("the sound's format changed".into());
        }
        maker.fill_hole(given.start, to)?;
        maker.write(samples, to)
    }

    fn start(&self, given: &Given, to: &mut Place) -> Result<Maker, String> {
        let given_rate = given.format.rate.max(1.0);
        let (rate, channels) = match self.wanted {
            Wanted::AsItComes => (given_rate.round() as u32, given.format.channels as u16),
            _ => (
                self.rate.unwrap_or(given_rate.round() as u32),
                self.channels.unwrap_or(given.format.channels as u16),
            ),
        };
        let mut media = Media::Pcm { rate, channels };
        let mut encoder = None;
        if self.wanted == Wanted::Aac {
            let aac = aac_media(rate, channels)?;
            let settings = SoundSettings {
                rate,
                channels,
                bit_rate: self.bit_rate.unwrap_or(USUAL_BITS_PER_CHANNEL * u32::from(channels)),
            };
            match SoundEncoder::new(settings) {
                Ok(made) => (media, encoder) = (aac, Some(made)),
                Err(reason) if cfg!(target_os = "android") => return Err(reason),
                Err(reason) => crate::log!("AVAssetWriter: {reason}; the sound is written plain"),
            }
        }
        to.describe(media, rate);
        Ok(Maker {
            given: Asbd {
                rate: given_rate,
                ..given.format
            },
            target: audio_file::pcm(f64::from(rate), u32::from(channels), 16, false, false),
            rate: Rate::new(given_rate, f64::from(rate), usize::from(channels)),
            encoder,
            start: given.start,
            given_frames: 0,
            made_frames: 0,
        })
    }

    /// Writes sound that is already packed, which only works for a kind the file can describe.
    fn pass_on(&self, given: &Given, to: &mut Place) -> Result<(), String> {
        let format = &given.format;
        if format.format != AUDIO_FORMAT_AAC || self.wanted == Wanted::Plain {
            let name = String::from_utf8_lossy(&format.format.to_be_bytes()).into_owned();
            return Err(format!("sound packed as '{name}' can't be written this way"));
        }
        let rate = format.rate.round().max(1.0) as u32;
        to.describe(aac_media(rate, format.channels as u16)?, rate);
        let packets = given.packets();
        let length = match packets.len() {
            1 if given.duration > 0.0 => given.duration,
            _ => PACKET_FRAMES as f64 / f64::from(rate),
        };
        for (place, packet) in packets.into_iter().enumerate() {
            to.append(packet, given.start + place as f64 * length, length)?;
        }
        Ok(())
    }

    /// Writes what is still inside.
    pub(super) fn finish(&mut self, to: &mut Place) -> Result<(), String> {
        self.maker.take().map_or(Ok(()), |mut maker| maker.finish(to))
    }
}

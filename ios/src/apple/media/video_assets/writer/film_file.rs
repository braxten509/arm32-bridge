//! A film written while it is recorded: H.264 or HEVC pictures and AAC sound in a QuickTime or MPEG-4 file.
//!
//! Used by `capture::movie_output` and by screen recording (`media::recording`). Uses `super::movie` for
//! the file, `super::encoding` for the picture track's setup and `video_toolbox` for the phone's encoders.
//! What is recorded goes to disk as it comes; only the tables are held until the end.
//!
//! Main parts, in order: `FilmShape`, `FilmFile` with its pictures and its sound, and finishing.

use super::encoding::update_video_atom;
use super::movie::{Media, Movie, Packet};
use crate::apple::media::video_toolbox::encoder::{EncodedFrame, Settings, VideoEncoder};
use crate::apple::media::video_toolbox::pictures::Picture;
use crate::apple::media::video_toolbox::sound_encoder::{decoder_setup, SoundEncoder, SoundSettings, PACKET_FRAMES};

/// Sound that comes this much later than it should is waited for with silence.
const GAP: f64 = 0.05;
const KEY_EVERY_SECONDS: f32 = 1.0;
/// How many bits a second a picture of this many dots takes at thirty pictures a second.
const BITS_PER_DOT: usize = 6;

/// What a film is to be like.
pub(crate) struct FilmShape<'a> {
    pub path: &'a str,
    /// A QuickTime file (`.mov`) rather than MPEG-4.
    pub quicktime: bool,
    pub hevc: bool,
    /// The size of its pictures as they are stored.
    pub width: usize,
    pub height: usize,
    /// How they are turned when shown: `a b c d x y`.
    pub transform: [f64; 6],
    pub frame_rate: f32,
    /// The rate and channels of its sound; none for a film without.
    pub sound: Option<(u32, u16)>,
}

/// The turning of a `width` x `height` picture by `angle` degrees clockwise.
pub(crate) fn turned(angle: i32, width: usize, height: usize) -> [f64; 6] {
    let (width, height) = (width as f64, height as f64);
    match angle.rem_euclid(360) {
        90 => [0.0, 1.0, -1.0, 0.0, height, 0.0],
        180 => [-1.0, 0.0, 0.0, -1.0, width, height],
        270 => [0.0, -1.0, 1.0, 0.0, 0.0, width],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

struct Sound {
    encoder: SoundEncoder,
    track: usize,
    rate: u32,
    channels: usize,
    /// Frames given to the encoder, and frames of the packets written.
    fed: u64,
    written: u64,
}

pub(crate) struct FilmFile {
    movie: Movie,
    pictures: usize,
    encoder: VideoEncoder,
    hevc: bool,
    frame_rate: f32,
    sound: Option<Sound>,
    /// The time of the first picture, and of the latest one, in seconds of the phone's clock.
    start: Option<f64>,
    last: f64,
    /// Bytes of pictures and sound written.
    size: u64,
}

impl FilmFile {
    /// A new file; one that is already there is left alone.
    pub(crate) fn create(shape: &FilmShape) -> Result<FilmFile, String> {
        let dots = shape.width * shape.height;
        let encoder = VideoEncoder::new(Settings {
            width: shape.width,
            height: shape.height,
            bit_rate: u32::try_from(dots * BITS_PER_DOT).unwrap_or(u32::MAX),
            frame_rate: shape.frame_rate,
            key_interval: (shape.frame_rate * KEY_EVERY_SECONDS).max(1.0) as u32,
            hevc: shape.hevc,
        })?;
        let mut movie = Movie::create(shape.path, shape.quicktime).map_err(|problem| problem.to_string())?;
        let settings = encoder.settings();
        let media = Media::Video {
            codec: if shape.hevc { *b"hvc1" } else { *b"avc1" },
            width: settings.width as u32,
            height: settings.height as u32,
            atom: Vec::new(),
        };
        let pictures = movie.add_track(media, shape.transform, "und", None);
        let sound = shape.sound.and_then(|(rate, channels)| {
            let setup = decoder_setup(rate, channels)?;
            let settings = SoundSettings {
                rate,
                channels,
                bit_rate: 64_000 * u32::from(channels),
            };
            let encoder = match SoundEncoder::new(settings) {
                Ok(encoder) => encoder,
                Err(reason) => {
                    crate::log!("recording: the film has no sound: {reason}");
                    return None;
                }
            };
            let media = Media::Aac {
                rate,
                channels,
                setup,
                channel_layout: Vec::new(),
            };
            Some(Sound {
                encoder,
                track: movie.add_track(media, turned(0, 0, 0), "und", None),
                rate,
                channels: usize::from(channels),
                fed: 0,
                written: 0,
            })
        });
        Ok(FilmFile {
            movie,
            pictures,
            encoder,
            hevc: shape.hevc,
            frame_rate: shape.frame_rate,
            sound,
            start: None,
            last: 0.0,
            size: 0,
        })
    }

    /// Adds a picture shown from `time` on; one that is not later than the last is left out.
    pub(crate) fn picture(&mut self, picture: &Picture, time: f64) -> Result<(), String> {
        let start = *self.start.get_or_insert(time);
        let since = time - start;
        if since > 0.0 && since <= self.last {
            return Ok(());
        }
        self.last = since;
        let frames = self.encoder.encode(picture, (since * 1e6).round() as i64, false)?;
        self.add_pictures(&frames)
    }

    fn add_pictures(&mut self, frames: &[EncodedFrame]) -> Result<(), String> {
        update_video_atom(&mut self.movie, self.pictures, self.hevc, self.encoder.parameter_sets());
        for frame in frames {
            let seconds = (frame.time_us as f64 / 1e6).max(0.0);
            let packet = Packet {
                data: &frame.data,
                present: seconds,
                decode: seconds,
                duration: 1.0 / f64::from(self.frame_rate.max(1.0)),
                explicit_duration: false,
                key: frame.keyframe,
            };
            self.size += frame.data.len() as u64;
            self.movie
                .append(self.pictures, &packet)
                .map_err(|problem| problem.to_string())?;
        }
        Ok(())
    }

    /// Adds interleaved sound whose first frame was heard at `time`. What comes before the first picture
    /// is left out.
    pub(crate) fn sound(&mut self, samples: &[f32], time: f64) -> Result<(), String> {
        let (Some(start), Some(sound)) = (self.start, self.sound.as_mut()) else {
            return Ok(());
        };
        let rate = f64::from(sound.rate);
        let since = time - start;
        let early = ((-since).max(0.0) * rate) as usize * sound.channels;
        let samples = samples.get(early..).unwrap_or_default();
        if samples.is_empty() {
            return Ok(());
        }
        let behind = since.max(0.0) - sound.fed as f64 / rate;
        let mut silence = 0;
        if behind > GAP {
            silence = (behind * rate) as usize * sound.channels;
        }
        let bytes: Vec<u8> = std::iter::repeat_n(0.0, silence)
            .chain(samples.iter().copied())
            .flat_map(|value: f32| ((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
            .collect();
        sound.fed += ((silence + samples.len()) / sound.channels) as u64;
        let packets = sound.encoder.encode(&bytes)?;
        self.add_sound(&packets)
    }

    fn add_sound(&mut self, packets: &[Vec<u8>]) -> Result<(), String> {
        let Some(sound) = self.sound.as_mut() else {
            return Ok(());
        };
        for data in packets {
            let start = sound.written as f64 / f64::from(sound.rate);
            sound.written += PACKET_FRAMES as u64;
            let packet = Packet {
                data,
                present: start,
                decode: start,
                duration: PACKET_FRAMES as f64 / f64::from(sound.rate),
                explicit_duration: true,
                key: true,
            };
            self.size += data.len() as u64;
            self.movie
                .append(sound.track, &packet)
                .map_err(|problem| problem.to_string())?;
        }
        Ok(())
    }

    /// Seconds of film so far.
    pub(crate) fn duration(&self) -> f64 {
        match self.start {
            Some(_) => self.last + 1.0 / f64::from(self.frame_rate.max(1.0)),
            None => 0.0,
        }
    }

    /// Bytes of pictures and sound so far.
    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// Writes what is still inside and the movie's tables; a film without pictures goes away.
    pub(crate) fn finish(mut self) -> Result<(), String> {
        if self.start.is_none() {
            return Err("nothing was recorded".into());
        }
        let frames = self.encoder.finish();
        self.add_pictures(&frames)?;
        if let Some(sound) = self.sound.as_mut() {
            let packets = sound.encoder.finish()?;
            self.add_sound(&packets)?;
        }
        self.movie.finalize_timings(None, None);
        self.movie.finish(false).map_err(|problem| problem.to_string())?;
        self.movie.keep();
        Ok(())
    }
}

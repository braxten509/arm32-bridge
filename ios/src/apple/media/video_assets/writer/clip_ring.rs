//! The last seconds of a screen recording, held encoded in memory until a clip of them is asked for.
//!
//! Used by screen recording (`media::screen_recording`). Uses `video_toolbox` for the phone's encoders,
//! `super::movie` to write a clip and `super::encoding` for its picture track's setup.
//!
//! Only encoded pictures and sound are held, a few megabytes. What is older than a clip can reach goes,
//! one stretch between two whole pictures at a time.
//!
//! Main parts, in order: `ClipRing`, taking pictures and sound, and writing a clip.

use std::collections::VecDeque;

use super::encoding::update_video_atom;
use super::movie::{Media, Movie, Packet};
use crate::apple::media::video_toolbox::encoder::{EncodedFrame, Settings, VideoEncoder};
use crate::apple::media::video_toolbox::pictures::Picture;
use crate::apple::media::video_toolbox::sound_encoder::{decoder_setup, SoundEncoder, SoundSettings, PACKET_FRAMES};

/// The longest clip an iPhone gives.
pub(crate) const LONGEST_CLIP: f64 = 15.0;
const BITS_PER_DOT: usize = 6;
const CHANNELS: u16 = 2;
/// Sound that comes this much later than it should moves on, leaving a gap.
const GAP: f64 = 0.05;

pub(crate) struct ClipRing {
    encoder: VideoEncoder,
    frame_rate: f32,
    sound: Option<(SoundEncoder, u32)>,
    /// The time of the first picture, in seconds of the phone's clock.
    start: Option<f64>,
    /// Encoded pictures and sound packets with their seconds since `start`.
    pictures: VecDeque<EncodedFrame>,
    packets: VecDeque<(f64, Vec<u8>)>,
    /// Where the next sound packet goes.
    next_sound: f64,
}

impl ClipRing {
    /// A ring for pictures of `width` x `height` and stereo sound of `rate`.
    pub(crate) fn new(width: usize, height: usize, frame_rate: f32, rate: u32) -> Result<ClipRing, String> {
        let bit_rate = u32::try_from(width * height * BITS_PER_DOT).unwrap_or(u32::MAX);
        let encoder = VideoEncoder::new(Settings {
            width,
            height,
            bit_rate,
            frame_rate,
            key_interval: frame_rate.max(1.0) as u32,
            hevc: false,
        })?;
        let sound = SoundEncoder::new(SoundSettings {
            rate,
            channels: CHANNELS,
            bit_rate: 64_000 * u32::from(CHANNELS),
        });
        let sound = match sound {
            Ok(encoder) => Some((encoder, rate)),
            Err(reason) => {
                crate::log!("recording: the clips have no sound: {reason}");
                None
            }
        };
        Ok(ClipRing {
            encoder,
            frame_rate,
            sound,
            start: None,
            pictures: VecDeque::new(),
            packets: VecDeque::new(),
            next_sound: 0.0,
        })
    }

    pub(crate) fn picture(&mut self, picture: &Picture, time: f64) -> Result<(), String> {
        let since = time - *self.start.get_or_insert(time);
        let frames = self.encoder.encode(picture, (since * 1e6).round() as i64, false)?;
        self.pictures.extend(frames);
        self.forget_old();
        Ok(())
    }

    /// Takes stereo sound whose first frame was heard at `time`.
    pub(crate) fn sound(&mut self, samples: &[f32], time: f64) -> Result<(), String> {
        let (Some(start), Some((encoder, rate))) = (self.start, self.sound.as_mut()) else {
            return Ok(());
        };
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|&value| ((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
            .collect();
        if time - start - self.next_sound > GAP {
            self.next_sound = time - start;
        }
        for packet in encoder.encode(&bytes)? {
            self.packets.push_back((self.next_sound, packet));
            self.next_sound += PACKET_FRAMES as f64 / f64::from(*rate);
        }
        Ok(())
    }

    fn seconds_of(frame: &EncodedFrame) -> f64 {
        (frame.time_us as f64 / 1e6).max(0.0)
    }

    /// Drops what no clip reaches: whole stretches, so that the ring always begins with a whole picture.
    fn forget_old(&mut self) {
        let Some(newest) = self.pictures.back().map(Self::seconds_of) else {
            return;
        };
        loop {
            let next_whole = self.pictures.iter().skip(1).position(|frame| frame.keyframe);
            match next_whole.map(|place| place + 1) {
                Some(place) if Self::seconds_of(&self.pictures[place]) <= newest - LONGEST_CLIP => {
                    self.pictures.drain(..place);
                }
                _ => break,
            }
        }
        let oldest = self.pictures.front().map_or(0.0, Self::seconds_of);
        while self.packets.front().is_some_and(|&(time, _)| time < oldest) {
            self.packets.pop_front();
        }
    }

    /// Writes the last `seconds` as an MPEG-4 film at `path`, where there is no file yet.
    pub(crate) fn write(&self, path: &str, seconds: f64) -> Result<(), String> {
        let Some(newest) = self.pictures.back().map(Self::seconds_of) else {
            return Err("nothing was recorded".into());
        };
        let wanted = newest - seconds.clamp(0.0, LONGEST_CLIP);
        // The last whole picture at or before the time wanted.
        let first = self
            .pictures
            .iter()
            .rposition(|frame| frame.keyframe && Self::seconds_of(frame) <= wanted)
            .unwrap_or(0);
        let begin = Self::seconds_of(&self.pictures[first]);
        let mut movie = Movie::create(path, false).map_err(|problem| problem.to_string())?;
        let settings = self.encoder.settings();
        let media = Media::Video {
            codec: *b"avc1",
            width: settings.width as u32,
            height: settings.height as u32,
            atom: Vec::new(),
        };
        let pictures = movie.add_track(media, super::turned(0, 0, 0), "und", None);
        update_video_atom(&mut movie, pictures, false, self.encoder.parameter_sets());
        for frame in self.pictures.iter().skip(first) {
            let present = Self::seconds_of(frame) - begin;
            let packet = Packet {
                data: &frame.data,
                present,
                decode: present,
                duration: 1.0 / f64::from(self.frame_rate.max(1.0)),
                explicit_duration: false,
                key: frame.keyframe,
            };
            movie.append(pictures, &packet).map_err(|problem| problem.to_string())?;
        }
        if let Some(&(_, rate)) = self.sound.as_ref() {
            if let Some(setup) = decoder_setup(rate, CHANNELS) {
                let media = Media::Aac {
                    rate,
                    channels: CHANNELS,
                    setup,
                    channel_layout: Vec::new(),
                };
                let track = movie.add_track(media, super::turned(0, 0, 0), "und", None);
                let packets = self.packets.iter().filter(|&&(time, _)| time >= begin);
                for (time, data) in packets {
                    let packet = Packet {
                        data,
                        present: time - begin,
                        decode: time - begin,
                        duration: PACKET_FRAMES as f64 / f64::from(rate),
                        explicit_duration: true,
                        key: true,
                    };
                    movie.append(track, &packet).map_err(|problem| problem.to_string())?;
                }
            }
        }
        movie.finalize_timings(None, None);
        movie.finish(false).map_err(|problem| problem.to_string())?;
        movie.keep();
        Ok(())
    }
}

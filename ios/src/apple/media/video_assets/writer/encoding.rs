//! Video and audio sample encoding helpers for `AVAssetWriterInput`.
//!
//! Used by `super::inputs` to parse output settings, encode `CVPixelBuffer` frames via
//! `VideoEncoder`, normalize linear PCM audio samples, and update MP4/QuickTime codec atoms.
//!
//! Uses `super::{asset_writer, inputs, movie}`, `crate::apple::audio::{audio_file, audio_queue}`,
//! `crate::apple::media::{core_video, video_toolbox}`, and `crate::apple::core_data`.
//!
//! Main parts, in order: default encoding constants, settings parsers, codec atom updater, video
//! pixel-buffer encoder, and audio sample converter.

use super::asset_writer;
use super::inputs::{
    InputState, AUDIO_FORMAT_AAC, DEFAULT_AUDIO_CHANNELS, DEFAULT_AUDIO_RATE, DEFAULT_VIDEO_HEIGHT, DEFAULT_VIDEO_WIDTH,
};
use super::movie::{Media, Movie, Packet};
use crate::apple::audio::{audio_file, audio_queue};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::media::video_toolbox::bitstream::{build_avcc, build_hvcc};
use crate::apple::media::video_toolbox::encoder::{Settings, VideoEncoder};
use crate::apple::media::video_toolbox::pictures;
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple_objects::runtime::Id;

const DEFAULT_VIDEO_BIT_RATE: u32 = 2_000_000;
const DEFAULT_VIDEO_FRAME_RATE: f32 = 30.0;
const DEFAULT_KEY_INTERVAL: u32 = 30;

fn dictionary_number(dictionary: Id, key: &str) -> Option<f64> {
    let value = collections::dictionary_named(dictionary, key);
    (value != 0 && collections::is_number(value)).then(|| collections::number_as_f64(value))
}

fn dictionary_text(dictionary: Id, key: &str) -> Option<String> {
    let value = collections::dictionary_named(dictionary, key);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

/// Parses `(hevc, width, height, bit_rate, frame_rate, key_interval)` from video settings.
pub(super) fn parse_video_settings(settings: Id) -> (bool, usize, usize, u32, f32, u32) {
    let hevc = dictionary_text(settings, "AVVideoCodecKey").is_some_and(|codec| codec == "hvc1" || codec == "hev1");
    let width = dictionary_number(settings, "AVVideoWidthKey")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_VIDEO_WIDTH, |value| value.round() as usize);
    let height = dictionary_number(settings, "AVVideoHeightKey")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_VIDEO_HEIGHT, |value| value.round() as usize);
    let compression = collections::dictionary_named(settings, "AVVideoCompressionPropertiesKey");
    let bit_rate = dictionary_number(compression, "AverageBitRate")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_VIDEO_BIT_RATE, |value| value.round() as u32);
    let frame_rate = dictionary_number(compression, "ExpectedFrameRate")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_VIDEO_FRAME_RATE, |value| value as f32);
    let key_interval = dictionary_number(compression, "MaxKeyFrameInterval")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_KEY_INTERVAL, |value| value.round() as u32);
    (hevc, width, height, bit_rate, frame_rate, key_interval)
}

/// Parses `(sample_rate, channels)` from audio output settings.
pub(super) fn parse_audio_settings(settings: Id) -> (u32, u16) {
    let rate = dictionary_number(settings, "AVSampleRateKey")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_AUDIO_RATE, |value| value.round() as u32);
    let channels = dictionary_number(settings, "AVNumberOfChannelsKey")
        .filter(|value| *value > 0.0)
        .map_or(DEFAULT_AUDIO_CHANNELS, |value| (value.round() as u16).clamp(1, 8));
    (rate, channels)
}

/// Populates the track's `avcC` or `hvcC` configuration atom once parameter sets are available.
pub(super) fn update_video_atom(movie: &mut Movie, track_index: usize, hevc: bool, parameter_sets: &[Vec<u8>]) {
    if parameter_sets.is_empty() {
        return;
    }
    if let Some(track) = movie.tracks.get_mut(track_index) {
        if let Media::Video { atom, .. } = &mut track.media {
            if atom.is_empty() {
                *atom = if hevc {
                    build_hvcc(4, parameter_sets)
                } else {
                    build_avcc(4, parameter_sets)
                };
            }
        }
    }
}

/// Encodes `pixel_buffer` via `VideoEncoder` and appends the resulting compressed packets to `Movie`.
pub(super) fn encode_and_write_picture(state: &mut InputState, pixel_buffer: Id, presentation_time: CmTime) -> bool {
    let Some(track_index) = state.track_index else {
        return false;
    };
    let Some(picture) = pictures::read(pixel_buffer) else {
        return false;
    };
    if state.encoder.is_none() {
        let (width, height) = if state.output_settings == 0 {
            (picture.width, picture.height)
        } else {
            (state.width, state.height)
        };
        let settings = Settings {
            width,
            height,
            bit_rate: state.bit_rate,
            frame_rate: state.frame_rate,
            key_interval: state.key_interval,
            hevc: state.hevc,
        };
        match VideoEncoder::new(settings) {
            Ok(encoder) => {
                state.width = encoder.settings().width;
                state.height = encoder.settings().height;
                state.encoder = Some(encoder);
            }
            Err(error) => {
                asset_writer::fail_writer(state.writer, -11800, &error);
                return false;
            }
        }
    }
    let time_seconds = if presentation_time.is_numeric() {
        presentation_time.seconds()
    } else {
        0.0
    };
    let time_us = (time_seconds * 1_000_000.0).round() as i64;
    let encoded = match state.encoder.as_mut().unwrap().encode(&picture, time_us, false) {
        Ok(frames) => frames,
        Err(error) => {
            asset_writer::fail_writer(state.writer, -11800, &error);
            return false;
        }
    };
    let sets = state.encoder.as_ref().unwrap().parameter_sets().to_vec();
    let (hevc, width, height) = (state.hevc, state.width as u32, state.height as u32);
    let duration = 1.0 / f64::from(state.frame_rate.max(1.0));
    asset_writer::with_movie(state.writer, |movie, session_start| {
        if let Some(track) = movie.tracks.get_mut(track_index) {
            if let Media::Video {
                width: track_width,
                height: track_height,
                ..
            } = &mut track.media
            {
                *track_width = width;
                *track_height = height;
            }
        }
        update_video_atom(movie, track_index, hevc, &sets);
        let base = session_start.unwrap_or(0.0);
        for frame in &encoded {
            let seconds = (frame.time_us as f64 / 1_000_000.0 - base).max(0.0);
            let packet = Packet {
                data: &frame.data,
                present: seconds,
                decode: seconds,
                duration,
                key: frame.keyframe,
            };
            movie
                .append(track_index, &packet)
                .map_err(|error| format!("Cannot write video frame: {error}"))?;
        }
        Ok(())
    })
    .is_ok()
}

/// Converts PCM or compressed audio from `sample` and writes it to the input's movie track.
pub(super) fn append_audio_sample(state: &mut InputState, sample: Id) -> bool {
    let Some(track_index) = state.track_index else {
        return false;
    };
    let Some((bytes, presentation_time, duration, description)) = read_sample_packet(sample) else {
        return false;
    };
    let format = core_video::with_sample_ref(sample, |entry| entry.format.as_deref().copied())
        .flatten()
        .or_else(|| {
            let description = if description != 0 {
                description
            } else {
                core_video::sample_format_description(sample)
            };
            core_video::with_part_ref(description, |part| part.format.as_deref().copied()).flatten()
        })
        .unwrap_or_else(|| {
            audio_file::pcm(
                f64::from(state.audio_rate),
                u32::from(state.audio_channels),
                16,
                false,
                false,
            )
        });
    let output_bytes = if format.format == audio_file::LPCM {
        if !audio_queue::pcm_supported(&format) {
            return false;
        }
        let target_channels = format.channels.clamp(1, 8);
        let target = audio_file::pcm(format.rate.max(1.0), target_channels, 16, false, false);
        let mut floats = Vec::new();
        audio_queue::read_pcm(&bytes, &format, &mut floats);
        let frames = floats.len() / target_channels as usize;
        let mut pcm_bytes = vec![0u8; frames * target.bytes_per_frame as usize];
        audio_queue::write_pcm(&floats, &target, &mut pcm_bytes);
        pcm_bytes
    } else {
        bytes
    };
    let present = if presentation_time.is_numeric() {
        presentation_time.seconds()
    } else {
        0.0
    };
    let length = if duration.is_numeric() && duration.seconds() > 0.0 {
        duration.seconds()
    } else {
        0.0
    };
    asset_writer::with_movie(state.writer, |movie, session_start| {
        if let Some(track) = movie.tracks.get_mut(track_index) {
            let rate = format.rate.round().max(1.0) as u32;
            let channels = format.channels.clamp(1, 8) as u16;
            track.media = if format.format == AUDIO_FORMAT_AAC {
                Media::Aac {
                    rate,
                    channels,
                    setup: Vec::new(),
                }
            } else {
                Media::Pcm { rate, channels }
            };
            track.scale = rate;
        }
        let relative = (present - session_start.unwrap_or(0.0)).max(0.0);
        let packet = Packet {
            data: &output_bytes,
            present: relative,
            decode: relative,
            duration: length,
            key: true,
        };
        movie
            .append(track_index, &packet)
            .map_err(|error| format!("Cannot write audio sample: {error}"))
    })
    .is_ok()
}

//! `AVAssetReader`, `AVAssetReaderOutput`, and `AVAssetReaderTrackOutput` audio and video decoding.
//!
//! Used by `super::register` to expose sample-by-sample track reading. Sound tracks decode to the
//! requested linear PCM format or return stored packets; H.264 and HEVC video tracks decode into
//! `CVPixelBuffer` sample buffers or return stored compressed packets.
//!
//! Uses `super::{tracks, video_reader}`, `super::super::core_video`, `crate::apple::audio::{
//! audio_file, audio_queue, sound}`, `crate::apple::services::extras`, `crate::apple::shared::{
//! object, properties}`, `crate::apple_objects::runtime`, `crate::fw::{collections, string}`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: status constants and active-reader table, `TrackReader` and `SoundReader`
//! types, `register`, `AVAssetReader` methods, output-format parsing, PCM/stored sample reading,
//! and output methods.

use super::super::core_media::prepare_tap;
use super::super::core_video::{self, CmTime, CmTimeRange};
use super::audio_mix::parameters_for_track;
use super::compositions::{audio_segments_for_track, is_composition, video_segments_for_track};
use super::reader_audio::{
    finalize_audio_chunk, next_decoded_floats, next_stored, CompositionAudioReader, DecodedAudioChunk, SoundReader,
    FRAMES_PER_SAMPLE,
};
use super::tracks::{asset_path, asset_tracks, track_media_type, track_of};
use super::video_composition::VideoCompositionReader;
use super::video_reader::VideoTrackReader;
use super::{AUDIO, ERROR_DECODER_NOT_FOUND, ERROR_DOMAIN, ERROR_FILE_FAILED_TO_PARSE, ERROR_UNKNOWN, VIDEO};
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::audio::audio_queue::{self, Decoder};
use crate::apple::audio::sound;
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_new};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;
use std::collections::HashMap;
use std::sync::Mutex;

const STATUS_UNKNOWN: isize = 0;
const STATUS_READING: isize = 1;
const STATUS_COMPLETED: isize = 2;
const STATUS_FAILED: isize = 3;
const STATUS_CANCELLED: isize = 4;

const MAX_OUTPUT_CHANNELS: u32 = 8;
const DEFAULT_FLOAT_BITS: u32 = 32;
const DEFAULT_INTEGER_BITS: u32 = 16;

static READERS: Mutex<Option<HashMap<Id, TrackReader>>> = Mutex::new(None);

enum TrackReader {
    Audio(Box<SoundReader>),
    CompositionAudio(Box<CompositionAudioReader>),
    Video(Box<VideoTrackReader>),
    VideoComposition(Box<VideoCompositionReader>),
}

/// Registers `AVAssetReader`, `AVAssetReaderOutput`, and `AVAssetReaderTrackOutput`.
pub(super) fn register() {
    let reader = define_class("AVAssetReader", "NSObject", 8);
    class_methods(reader, &[("assetReaderWithAsset:error:", reader_with_asset as usize)]);
    methods(
        reader,
        &[
            ("initWithAsset:error:", reader_init as usize),
            ("asset", reader_asset as usize),
            ("outputs", reader_outputs as usize),
            ("status", reader_status_method as usize),
            ("error", reader_error as usize),
            ("timeRange", reader_time_range as usize),
            ("setTimeRange:", reader_set_time_range as usize),
            ("canAddOutput:", reader_can_add_output as usize),
            ("addOutput:", reader_add_output as usize),
            ("startReading", reader_start as usize),
            ("cancelReading", reader_cancel as usize),
        ],
    );
    let output = define_class("AVAssetReaderOutput", "NSObject", 8);
    methods(
        output,
        &[
            ("mediaType", output_media_type as usize),
            ("alwaysCopiesSampleData", output_copies as usize),
            ("setAlwaysCopiesSampleData:", output_set_copies as usize),
            ("copyNextSampleBuffer", output_copy_next as usize),
        ],
    );
    let track_output = define_class("AVAssetReaderTrackOutput", "AVAssetReaderOutput", 8);
    class_methods(
        track_output,
        &[(
            "assetReaderTrackOutputWithTrack:outputSettings:",
            output_with_track as usize,
        )],
    );
    methods(
        track_output,
        &[
            ("initWithTrack:outputSettings:", output_init as usize),
            ("track", output_track as usize),
            ("outputSettings", output_settings as usize),
        ],
    );
}

fn reader_status(reader: Id) -> isize {
    property_get(reader, "status").unwrap_or(STATUS_UNKNOWN as u64) as isize
}

fn fail(reader: Id, code: isize, text: &str) {
    crate::log!("AVAssetReader: {text}");
    property_set(reader, "status", STATUS_FAILED as u64);
    property_set_new(reader, "error", extras::error(ERROR_DOMAIN, code, text));
}

extern "C" fn reader_with_asset(class: Class, selector: Sel, asset: Id, error: *mut Id) -> Id {
    reader_init(runtime::alloc_instance(class), selector, asset, error)
}

extern "C" fn reader_init(this: Id, _selector: Sel, asset: Id, error: *mut Id) -> Id {
    let readable = if is_composition(asset) {
        !collections::array_items(runtime::send(asset, "tracks", &[])).is_empty()
    } else {
        asset != 0 && asset_path(asset).is_some() && !asset_tracks(asset).is_empty()
    };
    if !readable {
        if !error.is_null() {
            unsafe {
                *error = extras::error_autoreleased(
                    ERROR_DOMAIN,
                    ERROR_FILE_FAILED_TO_PARSE,
                    "The asset can't be read (not a local file this layer reads)",
                )
            };
        }
        return 0;
    }
    property_set_held(this, "asset", asset);
    property_set(this, "outputs", collections::array_from(&[]) as u64);
    let range = CmTimeRange {
        start: CmTime::new(0, 1),
        duration: CmTime {
            flags: core_video::TIME_VALID | core_video::TIME_POSITIVE_INFINITY,
            ..CmTime::INVALID
        },
    };
    property_set(this, "timeRange", leak(range) as u64);
    this
}

extern "C" fn reader_asset(this: Id, _selector: Sel) -> Id {
    property_get(this, "asset").unwrap_or(0) as Id
}

extern "C" fn reader_outputs(this: Id, _selector: Sel) -> Id {
    property_get(this, "outputs").unwrap_or(0) as Id
}

extern "C" fn reader_status_method(this: Id, _selector: Sel) -> isize {
    reader_status(this)
}

extern "C" fn reader_error(this: Id, _selector: Sel) -> Id {
    property_get(this, "error").unwrap_or(0) as Id
}

extern "C" fn reader_time_range(this: Id, _selector: Sel) -> CmTimeRange {
    property_get(this, "timeRange")
        .map(|pointer| unsafe { *(pointer as *const CmTimeRange) })
        .unwrap_or_default()
}

extern "C" fn reader_set_time_range(this: Id, _selector: Sel, range: CmTimeRange) {
    if reader_status(this) == STATUS_UNKNOWN {
        property_set(this, "timeRange", leak(range) as u64);
    }
}

extern "C" fn reader_can_add_output(this: Id, _selector: Sel, output: Id) -> bool {
    let track = property_get(output, "track").unwrap_or(0) as Id;
    let owner = reader_asset(this, 0);
    let belongs = track_of(track).is_some_and(|(asset, _)| asset == owner)
        || (track != 0 && runtime::responds(track, "asset") && runtime::send(track, "asset", &[]) == owner);
    reader_status(this) == STATUS_UNKNOWN && property_get(output, "reader").is_none() && belongs
}

extern "C" fn reader_add_output(this: Id, selector: Sel, output: Id) {
    if !reader_can_add_output(this, selector, output) {
        crate::log!("AVAssetReader: an output that can't be added was added; ignored");
        return;
    }
    property_set(output, "reader", this as u64);
    let mut list = collections::array_items(reader_outputs(this, selector));
    list.push(output);
    property_set(this, "outputs", collections::array_from(&list) as u64);
}

/// Parses the requested linear PCM format from `AVAssetReaderTrackOutput` settings (`None` means as stored).
fn output_format(settings: Id, source: &Asbd, rate: f64) -> Result<Option<Asbd>, String> {
    if settings == 0 {
        return Ok(None);
    }
    let get = |key: &str| runtime::send(settings, "objectForKey:", &[string::make(key)]) as Id;
    let number = |key: &str| {
        let value = get(key);
        (value != 0).then(|| collections::number_as_f64(value))
    };
    let format = number("AVFormatIDKey")
        .map(|value| value as u32)
        .unwrap_or(audio_file::LPCM);
    if format != audio_file::LPCM {
        return Err(format!(
            "output format {} isn't supported (only linear PCM)",
            sound::four_cc(format)
        ));
    }
    let rate = number("AVSampleRateKey")
        .filter(|&sample_rate| sample_rate > 0.0)
        .unwrap_or(rate);
    let channels = number("AVNumberOfChannelsKey")
        .map(|channel_count| channel_count as u32)
        .filter(|&channel_count| channel_count > 0)
        .unwrap_or(source.channels.max(1));
    let float = number("AVLinearPCMIsFloatKey").is_some_and(|value| value != 0.0);
    let bits = number("AVLinearPCMBitDepthKey")
        .map(|bit_depth| bit_depth as u32)
        .unwrap_or(if float {
            DEFAULT_FLOAT_BITS
        } else {
            DEFAULT_INTEGER_BITS
        });
    let big_endian = number("AVLinearPCMIsBigEndianKey").is_some_and(|value| value != 0.0);
    let non_interleaved = number("AVLinearPCMIsNonInterleaved").is_some_and(|value| value != 0.0);
    let mut output = audio_file::pcm(rate, channels.min(MAX_OUTPUT_CHANNELS), bits, float, big_endian);
    if !audio_queue::pcm_supported(&output) {
        return Err(format!(
            "{bits}-bit {} output isn't supported",
            if float { "float" } else { "integer" }
        ));
    }
    if non_interleaved {
        let sample_bytes = bits.div_ceil(8).max(1);
        output.flags |= audio_file::FLAG_NON_INTERLEAVED;
        output.bytes_per_frame = sample_bytes;
        output.bytes_per_packet = sample_bytes;
    }
    Ok(Some(output))
}

extern "C" fn reader_start(this: Id, selector: Sel) -> bool {
    if reader_status(this) != STATUS_UNKNOWN {
        return false;
    }
    let asset = reader_asset(this, selector);
    let range = reader_time_range(this, selector);
    let mut opened = Vec::new();
    for output in collections::array_items(reader_outputs(this, selector)) {
        let track = property_get(output, "track").unwrap_or(0) as Id;
        let settings = property_get(output, "settings").unwrap_or(0) as Id;
        let video_composition = if runtime::responds(output, "videoComposition") {
            runtime::send(output, "videoComposition", &[])
        } else {
            0
        };
        if video_composition != 0 {
            match VideoCompositionReader::open(asset, video_composition, range) {
                Ok(comp_reader) => {
                    let custom = comp_reader.custom_compositor();
                    property_set_held(output, "customVideoCompositor", custom);
                    opened.push((output, TrackReader::VideoComposition(Box::new(comp_reader))));
                    continue;
                }
                Err(error) => {
                    fail(this, ERROR_DECODER_NOT_FOUND, &error);
                    return false;
                }
            }
        }
        if let Some(video_clips) = video_segments_for_track(track) {
            let media = string::get(runtime::send(track, "mediaType", &[]));
            let track_id = runtime::send(track, "trackID", &[]) as i32;
            if media == VIDEO {
                match VideoTrackReader::open_segments(video_clips, settings, range) {
                    Ok(video_reader) => {
                        opened.push((output, TrackReader::Video(Box::new(video_reader))));
                        continue;
                    }
                    Err(error) => {
                        fail(this, ERROR_DECODER_NOT_FOUND, &error);
                        return false;
                    }
                }
            }
            if media == AUDIO {
                let audio_clips = audio_segments_for_track(track).unwrap_or_default();
                let default_source = audio_file::pcm(44_100.0, 2, DEFAULT_INTEGER_BITS, false, false);
                let target_format = match output_format(settings, &default_source, 44_100.0) {
                    Ok(Some(format)) => format,
                    Ok(None) => default_source,
                    Err(error) => {
                        fail(this, ERROR_DECODER_NOT_FOUND, &error);
                        return false;
                    }
                };
                let audio_mix = if runtime::responds(output, "audioMix") {
                    runtime::send(output, "audioMix", &[])
                } else {
                    0
                };
                let (mix_parameters, tap) = parameters_for_track(audio_mix, track_id).unwrap_or((0, 0));
                if tap != 0 {
                    let processing_format = Asbd {
                        rate: target_format.rate.max(1.0),
                        format: audio_file::LPCM,
                        flags: audio_file::FLAG_FLOAT | audio_file::FLAG_PACKED | audio_file::FLAG_NON_INTERLEAVED,
                        bytes_per_packet: 4,
                        frames_per_packet: 1,
                        bytes_per_frame: 4,
                        channels: target_format.channels.max(1),
                        bits: DEFAULT_FLOAT_BITS,
                        reserved: 0,
                    };
                    prepare_tap(tap, FRAMES_PER_SAMPLE as isize, &processing_format);
                }
                match CompositionAudioReader::open(audio_clips, target_format, range, mix_parameters, tap) {
                    Ok(comp_audio) => {
                        opened.push((output, TrackReader::CompositionAudio(Box::new(comp_audio))));
                        continue;
                    }
                    Err(error) => {
                        fail(this, ERROR_FILE_FAILED_TO_PARSE, &error);
                        return false;
                    }
                }
            }
            fail(
                this,
                ERROR_DECODER_NOT_FOUND,
                "Unsupported composition track media type",
            );
            return false;
        }
        let Some(path) = asset_path(asset) else {
            fail(this, ERROR_UNKNOWN, "the asset is not a local file");
            return false;
        };
        let Some((_, info)) = track_of(track) else { continue };
        if info.media == VIDEO {
            match VideoTrackReader::open(&path, info.id, settings, range) {
                Ok(video_reader) => {
                    opened.push((output, TrackReader::Video(Box::new(video_reader))));
                    continue;
                }
                Err(error) => {
                    fail(this, ERROR_DECODER_NOT_FOUND, &format!("{path}: {error}"));
                    return false;
                }
            }
        }
        if info.media != AUDIO {
            fail(
                this,
                ERROR_DECODER_NOT_FOUND,
                &format!(
                    "{path}: {} track media '{}' can't be read here",
                    sound::four_cc(info.codec),
                    info.media
                ),
            );
            return false;
        }
        let first_sound = asset_tracks(asset)
            .into_iter()
            .filter_map(track_of)
            .find(|(_, track_info)| track_info.media == AUDIO)
            .map(|(_, track_info)| track_info.id);
        if first_sound != Some(info.id) {
            fail(
                this,
                ERROR_DECODER_NOT_FOUND,
                &format!("{path}: only a movie's first sound track can be read here"),
            );
            return false;
        }
        // Only the sound is read in (a movie's pictures stay on disk).
        let parsed = match audio_file::parse_path(&path).map_err(|code| sound::four_cc(code as u32)) {
            Ok(parsed) => parsed,
            Err(error) => {
                fail(this, ERROR_FILE_FAILED_TO_PARSE, &format!("{path}: {error}"));
                return false;
            }
        };
        let decoder = match Decoder::new(&parsed.format, &parsed.cookie) {
            Ok(decoder) => Some(decoder),
            Err(error) if settings != 0 => {
                fail(this, ERROR_DECODER_NOT_FOUND, &format!("{path}: {error}"));
                return false;
            }
            Err(_) => None,
        };
        let rate = decoder
            .as_ref()
            .map(|decoder| decoder.rate)
            .unwrap_or(parsed.format.rate);
        let target_format = match output_format(settings, &parsed.format, rate) {
            Ok(Some(format)) => format,
            Ok(None) => parsed.format,
            Err(error) => {
                fail(this, ERROR_DECODER_NOT_FOUND, &error);
                return false;
            }
        };
        let decoder = if settings == 0 { None } else { decoder };
        let start = if range.start.is_numeric() {
            (range.start.seconds().max(0.0) * rate) as u64
        } else {
            0
        };
        let end = if range.duration.is_numeric() {
            start.saturating_add((range.duration.seconds().max(0.0) * rate) as u64)
        } else {
            u64::MAX
        };
        let skip = start + parsed.priming as u64;
        let end = end
            .saturating_add(parsed.priming as u64)
            .min(parsed.priming as u64 + parsed.valid_frames());
        // Decoded sound is timed from the range start, in the output's frames.
        let first = (start as f64 * target_format.rate / rate.max(1.0)) as u64;
        let audio_mix = if runtime::responds(output, "audioMix") {
            runtime::send(output, "audioMix", &[])
        } else {
            0
        };
        let (mix_parameters, tap) = parameters_for_track(audio_mix, info.id).unwrap_or((0, 0));
        if tap != 0 {
            let processing_format = Asbd {
                rate: target_format.rate.max(1.0),
                format: audio_file::LPCM,
                flags: audio_file::FLAG_FLOAT | audio_file::FLAG_PACKED | audio_file::FLAG_NON_INTERLEAVED,
                bytes_per_packet: 4,
                frames_per_packet: 1,
                bytes_per_frame: 4,
                channels: target_format.channels.max(1),
                bits: DEFAULT_FLOAT_BITS,
                reserved: 0,
            };
            prepare_tap(tap, FRAMES_PER_SAMPLE as isize, &processing_format);
        }
        opened.push((
            output,
            TrackReader::Audio(Box::new(SoundReader {
                parsed,
                decoder,
                output_format: target_format,
                next_packet: 0,
                pending: Vec::new(),
                skip,
                end,
                decoded_frames: 0,
                sent_frames: first,
                position: 0.0,
                mix_parameters: counted::retain(mix_parameters),
                tap: counted::retain(tap),
                tap_started: false,
            })),
        ));
    }
    let mut guard = READERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    for (output, track_reader) in opened {
        table.insert(output, track_reader);
    }
    property_set(this, "status", STATUS_READING as u64);
    true
}

extern "C" fn reader_cancel(this: Id, selector: Sel) {
    if matches!(reader_status(this), STATUS_UNKNOWN | STATUS_READING) {
        property_set(this, "status", STATUS_CANCELLED as u64);
    }
    let mut removed = Vec::new();
    for output in collections::array_items(reader_outputs(this, selector)) {
        if let Some(track_reader) = READERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|readers| readers.remove(&output))
        {
            removed.push(track_reader);
        }
    }
    drop(removed);
}

extern "C" fn output_with_track(class: Class, selector: Sel, track: Id, settings: Id) -> Id {
    output_init(runtime::alloc_instance(class), selector, track, settings)
}

extern "C" fn output_init(this: Id, _selector: Sel, track: Id, settings: Id) -> Id {
    property_set(this, "track", track as u64);
    property_set_held(this, "settings", settings);
    this
}

extern "C" fn output_track(this: Id, _selector: Sel) -> Id {
    property_get(this, "track").unwrap_or(0) as Id
}

extern "C" fn output_settings(this: Id, _selector: Sel) -> Id {
    property_get(this, "settings").unwrap_or(0) as Id
}

extern "C" fn output_media_type(this: Id, selector: Sel) -> Id {
    track_media_type(output_track(this, selector), selector)
}

extern "C" fn output_copies(this: Id, _selector: Sel) -> bool {
    property_get(this, "noCopies").unwrap_or(0) == 0
}

extern "C" fn output_set_copies(this: Id, _selector: Sel, copies: bool) {
    property_set(this, "noCopies", (!copies) as u64);
}

extern "C" fn output_copy_next(this: Id, _selector: Sel) -> Id {
    let reader = property_get(this, "reader").unwrap_or(0) as Id;
    if reader == 0 || reader_status(reader) != STATUS_READING {
        return 0;
    }
    enum NextResult {
        Ready(Id),
        DecodedAudio(DecodedAudioChunk),
        Done,
        Failed(String),
    }
    let result = {
        let mut guard = READERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(track_reader) = guard.as_mut().and_then(|readers| readers.get_mut(&this)) else {
            return 0;
        };
        match track_reader {
            TrackReader::Audio(sound_reader) => {
                if sound_reader.decoder.is_some() {
                    match next_decoded_floats(sound_reader) {
                        Some(chunk) => NextResult::DecodedAudio(chunk),
                        None => NextResult::Done,
                    }
                } else {
                    match next_stored(sound_reader) {
                        Some((bytes, samples, frames, frame_time)) => {
                            let format = sound_reader.output_format;
                            let rate = format.rate.round().clamp(1.0, i32::MAX as f64) as i32;
                            NextResult::Ready(core_video::make_audio_sample(
                                bytes,
                                format,
                                samples,
                                frames,
                                CmTime::new(frame_time as i64, rate),
                            ))
                        }
                        None => NextResult::Done,
                    }
                }
            }
            TrackReader::CompositionAudio(comp_reader) => match comp_reader.next_chunk() {
                Some(chunk) => NextResult::DecodedAudio(chunk),
                None => NextResult::Done,
            },
            TrackReader::Video(video_reader) => match video_reader.next_sample_buffer() {
                Some(buffer) => NextResult::Ready(buffer),
                None => NextResult::Done,
            },
            TrackReader::VideoComposition(comp_reader) => match comp_reader.next_sample_buffer() {
                Ok(Some(buffer)) => NextResult::Ready(buffer),
                Ok(None) => NextResult::Done,
                Err(reason) => NextResult::Failed(reason),
            },
        }
    };
    match result {
        NextResult::Ready(buffer) => buffer,
        NextResult::DecodedAudio(chunk) => finalize_audio_chunk(chunk),
        NextResult::Failed(reason) => {
            fail(reader, ERROR_UNKNOWN, &reason);
            0
        }
        NextResult::Done => {
            // Drop any removed reader outside the READERS lock so tap `unprepare` never runs locked.
            let removed = READERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|readers| readers.remove(&this));
            drop(removed);
            let outputs = collections::array_items(property_get(reader, "outputs").unwrap_or(0) as Id);
            let busy = READERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
                .is_some_and(|readers| outputs.iter().any(|output| readers.contains_key(output)));
            if !busy {
                property_set(reader, "status", STATUS_COMPLETED as u64);
            }
            0
        }
    }
}

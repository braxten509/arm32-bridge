//! `AVMutableMovieTrack` setters, timeline edits, and sample appending.
//!
//! Used by `super::movie_tracks` to register `AVMutableMovieTrack` as a subclass of `AVMovieTrack`
//! with property mutation, segment editing, and sample buffer appending into media storage.
//!
//! Uses `super::{movie_tracks, movies, segments, tracks}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, mutable track property handlers, segment editing handlers,
//! and sample-buffer append / media time-range insertion handlers.

use super::movie_samples::{append_bytes_to_storage, copy_samples_into_storage, SampleEntry};
use super::movie_tracks::{set_error, track_timescale, MOVIE_TRACKS};
use super::movies::{mark_movie_modified, movie_default_storage_id, storage_url_of, url_file_path};
use super::segments::{insert_record, remove_range, scale_range, TrackSegmentRecord};
use super::tracks::track_of;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Size, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeMapping, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_SIZE_WITH_VALUE: usize = 16;

/// Registers `AVMutableMovieTrack` on top of `AVMovieTrack`.
pub(super) fn register() {
    let mutable_track = define_class("AVMutableMovieTrack", "AVMovieTrack", OBJECT_SIZE_WITH_VALUE);
    methods(
        mutable_track,
        &[
            ("setMediaDataStorage:", track_set_media_storage as usize),
            ("sampleReferenceBaseURL", track_reference_base_url as usize),
            ("setSampleReferenceBaseURL:", track_set_reference_base_url as usize),
            ("setEnabled:", track_set_enabled as usize),
            ("timescale", track_timescale as usize),
            ("setTimescale:", track_set_timescale as usize),
            ("setLanguageCode:", track_set_language_code as usize),
            ("setExtendedLanguageTag:", track_set_extended_language as usize),
            ("setNaturalSize:", track_set_natural_size as usize),
            ("setPreferredTransform:", track_set_preferred_transform as usize),
            ("layer", track_layer as usize),
            ("setLayer:", track_set_layer as usize),
            ("cleanApertureDimensions", track_clean_aperture as usize),
            ("setCleanApertureDimensions:", track_set_clean_aperture as usize),
            ("productionApertureDimensions", track_production_aperture as usize),
            (
                "setProductionApertureDimensions:",
                track_set_production_aperture as usize,
            ),
            ("encodedPixelsDimensions", track_encoded_pixels as usize),
            ("setEncodedPixelsDimensions:", track_set_encoded_pixels as usize),
            ("setPreferredVolume:", track_set_preferred_volume as usize),
            ("preferredMediaChunkSize", track_chunk_size as usize),
            ("setPreferredMediaChunkSize:", track_set_chunk_size as usize),
            ("preferredMediaChunkDuration", track_chunk_duration as usize),
            ("setPreferredMediaChunkDuration:", track_set_chunk_duration as usize),
            ("preferredMediaChunkAlignment", track_chunk_alignment as usize),
            ("setPreferredMediaChunkAlignment:", track_set_chunk_alignment as usize),
            ("setAlternateGroupID:", track_set_alternate_group as usize),
            ("setMetadata:", track_set_metadata as usize),
            (
                "insertTimeRange:ofTrack:atTime:copySampleData:error:",
                track_insert_range as usize,
            ),
            ("insertEmptyTimeRange:", track_insert_empty as usize),
            ("removeTimeRange:", track_remove_range as usize),
            ("scaleTimeRange:toDuration:", track_scale_range as usize),
            (
                "appendSampleBuffer:decodeTime:presentationTime:error:",
                track_append_sample as usize,
            ),
            ("insertMediaTimeRange:intoTimeRange:", track_insert_media_range as usize),
        ],
    );
}

extern "C" fn track_set_alternate_group(this: Id, _: Sel, group_id: isize) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.alternate_group_id = group_id;
        state.modified = true;
    }
}

extern "C" fn track_set_media_storage(this: Id, _: Sel, storage: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .media_storage,
            counted::retain(storage),
        );
        counted::release(old);
    }
}

extern "C" fn track_reference_base_url(this: Id, _: Sel) -> Id {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sample_reference_base_url
    })
}

extern "C" fn track_set_reference_base_url(this: Id, _: Sel, url: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .sample_reference_base_url,
            counted::retain(url),
        );
        counted::release(old);
    }
}

extern "C" fn track_set_timescale(this: Id, _: Sel, scale: i32) {
    if scale > 0 {
        if let Some(lock) = MOVIE_TRACKS.value(this) {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.timescale = scale;
            state.modified = true;
        }
    }
}

extern "C" fn track_set_natural_size(this: Id, _: Sel, size: Size) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.natural_size = size;
        state.modified = true;
    }
}

extern "C" fn track_set_preferred_transform(this: Id, _: Sel, transform: Transform) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.preferred_transform = transform;
        state.modified = true;
    }
}

extern "C" fn track_set_preferred_volume(this: Id, _: Sel, volume: f32) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.preferred_volume = volume;
        state.modified = true;
    }
}

extern "C" fn track_set_language_code(this: Id, _: Sel, code: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let copied = if code != 0 { runtime::send(code, "copy", &[]) } else { 0 };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .language_code,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn track_set_extended_language(this: Id, _: Sel, tag: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let copied = if tag != 0 { runtime::send(tag, "copy", &[]) } else { 0 };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .extended_language_tag,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn track_set_enabled(this: Id, _: Sel, enabled: bool) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.enabled = enabled;
        state.modified = true;
    }
}

extern "C" fn track_set_metadata(this: Id, _: Sel, metadata_array: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        let copied = if metadata_array != 0 {
            collections::array_from(&collections::array_items(metadata_array))
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).metadata,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn track_layer(this: Id, _: Sel) -> isize {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).layer
    })
}

extern "C" fn track_set_layer(this: Id, _: Sel, layer: isize) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).layer = layer;
    }
}

extern "C" fn track_clean_aperture(this: Id, _: Sel) -> Size {
    MOVIE_TRACKS.value(this).map_or_else(Size::default, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clean_aperture
    })
}

extern "C" fn track_set_clean_aperture(this: Id, _: Sel, size: Size) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clean_aperture = size;
    }
}

extern "C" fn track_production_aperture(this: Id, _: Sel) -> Size {
    MOVIE_TRACKS.value(this).map_or_else(Size::default, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .production_aperture
    })
}

extern "C" fn track_set_production_aperture(this: Id, _: Sel, size: Size) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .production_aperture = size;
    }
}

extern "C" fn track_encoded_pixels(this: Id, _: Sel) -> Size {
    MOVIE_TRACKS.value(this).map_or_else(Size::default, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .encoded_pixels
    })
}

extern "C" fn track_set_encoded_pixels(this: Id, _: Sel, size: Size) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .encoded_pixels = size;
    }
}

extern "C" fn track_chunk_size(this: Id, _: Sel) -> isize {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_size
    })
}

extern "C" fn track_set_chunk_size(this: Id, _: Sel, size: isize) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_size = size;
    }
}

extern "C" fn track_chunk_duration(this: Id, _: Sel) -> CmTime {
    MOVIE_TRACKS.value(this).map_or(CmTime::INVALID, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_duration
    })
}

extern "C" fn track_set_chunk_duration(this: Id, _: Sel, duration: CmTime) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_duration = duration;
    }
}

extern "C" fn track_chunk_alignment(this: Id, _: Sel) -> isize {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_alignment
    })
}

extern "C" fn track_set_chunk_alignment(this: Id, _: Sel, alignment: isize) {
    if let Some(lock) = MOVIE_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_chunk_alignment = alignment;
    }
}

/// Resolves the effective `AVMediaDataStorage` for a track without nesting track and movie locks.
fn resolve_track_storage_retained(track_lock: &std::sync::Mutex<super::movie_tracks::MovieTrackState>) -> (Id, Id) {
    let (track_storage, movie) = {
        let state = track_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (counted::retain(state.media_storage), state.movie)
    };
    if track_storage != 0 {
        return (track_storage, movie);
    }
    let fallback = if movie != 0 {
        counted::retain(movie_default_storage_id(movie))
    } else {
        0
    };
    (fallback, movie)
}

/// Inserts a source track's time range into a mutable movie track at `start_time`.
pub(super) extern "C" fn track_insert_range(
    this: Id,
    _: Sel,
    time_range: CmTimeRange,
    source_track: Id,
    start_time: CmTime,
    copy_sample_data: bool,
    error: *mut Id,
) -> bool {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        set_error(error, "Movie track is not initialized");
        return false;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() || !start_time.is_numeric() {
        set_error(error, "Invalid time range or start time");
        return false;
    }
    let (source_url, source_track_id, source_size) = if source_track != 0 {
        if let Some((asset, info)) = track_of(source_track) {
            (
                property_get(asset, "url").unwrap_or(0) as Id,
                info.id,
                Size {
                    width: info.width,
                    height: info.height,
                },
            )
        } else {
            let asset = runtime::send(source_track, "asset", &[]);
            let url = if asset != 0 {
                property_get(asset, "url").unwrap_or(0) as Id
            } else {
                0
            };
            let id = runtime::send(source_track, "trackID", &[]) as i32;
            (url, id, Size::default())
        }
    } else {
        (0, 0, Size::default())
    };

    let mut copied_payload: Option<(Vec<u8>, Vec<SampleEntry>, i32, Id)> = None;
    if copy_sample_data && source_track != 0 {
        let (storage_id, _) = resolve_track_storage_retained(lock);
        if storage_id == 0 {
            set_error(error, "copySampleData requires a mediaDataStorage");
            return false;
        }
        let storage_url = storage_url_of(storage_id);
        let Some(storage_path) = url_file_path(storage_url) else {
            counted::release(storage_id);
            set_error(error, "mediaDataStorage URL is not a writable file path");
            return false;
        };
        let Some(source_path) = url_file_path(source_url) else {
            counted::release(storage_id);
            set_error(error, "Source track URL is not a local file path");
            return false;
        };
        match copy_samples_into_storage(
            &source_path,
            source_track_id,
            time_range.start.seconds(),
            time_range.duration.seconds(),
            &storage_path,
        ) {
            Ok((stsd_payload, entries, source_scale)) => {
                copied_payload = Some((stsd_payload, entries, source_scale, counted::retain(storage_url)));
            }
            Err(reason) => {
                counted::release(storage_id);
                set_error(error, &reason);
                return false;
            }
        }
        counted::release(storage_id);
    }

    let movie = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.natural_size.width == 0.0 && source_size.width > 0.0 {
            state.natural_size = source_size;
        }
        let segment_url = if let Some((stsd_payload, entries, source_scale, storage_url)) = copied_payload {
            if state.sample_table.stsd_payload.is_empty() && !stsd_payload.is_empty() {
                state.sample_table.stsd_payload = stsd_payload;
            }
            if state.timescale <= 0 || state.sample_table.entries.is_empty() {
                state.timescale = source_scale.max(1);
            }
            state.sample_table.entries.extend(entries);
            storage_url
        } else {
            counted::retain(source_url)
        };
        let record = if source_track == 0 {
            TrackSegmentRecord::empty(CmTimeRange {
                start: start_time,
                duration: time_range.duration,
            })
        } else {
            TrackSegmentRecord::with_source(
                segment_url,
                source_track_id,
                CmTimeMapping {
                    source: time_range,
                    target: CmTimeRange {
                        start: start_time,
                        duration: time_range.duration,
                    },
                },
            )
        };
        counted::release(segment_url);
        insert_record(&mut state.segments, record, start_time.seconds());
        state.modified = true;
        state.movie
    };
    mark_movie_modified(movie);
    true
}

/// Inserts an empty segment covering `time_range` on a mutable movie track.
pub(super) extern "C" fn track_insert_empty(this: Id, _: Sel, time_range: CmTimeRange) {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() {
        return;
    }
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    insert_record(
        &mut state.segments,
        TrackSegmentRecord::empty(time_range),
        time_range.start.seconds(),
    );
    state.modified = true;
}

/// Removes `time_range` from a mutable movie track and shifts later segments earlier.
pub(super) extern "C" fn track_remove_range(this: Id, _: Sel, time_range: CmTimeRange) {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() {
        return;
    }
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    remove_range(
        &mut state.segments,
        time_range.start.seconds(),
        time_range.duration.seconds(),
    );
    state.modified = true;
}

/// Scales `time_range` to `duration` on a mutable movie track.
pub(super) extern "C" fn track_scale_range(this: Id, _: Sel, time_range: CmTimeRange, duration: CmTime) {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() || !duration.is_numeric() {
        return;
    }
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    scale_range(
        &mut state.segments,
        time_range.start.seconds(),
        time_range.duration.seconds(),
        duration.seconds(),
    );
    state.modified = true;
}

extern "C" fn track_append_sample(
    this: Id,
    _: Sel,
    sample_buffer: Id,
    decode_time_out: *mut CmTime,
    presentation_time_out: *mut CmTime,
    error: *mut Id,
) -> bool {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        set_error(error, "Movie track is not initialized");
        return false;
    };
    if sample_buffer == 0 {
        set_error(error, "Sample buffer is nil");
        return false;
    }
    let Some((bytes, presentation_time, duration, _format_description)) =
        crate::apple::media::video_toolbox::sample_buffers::read_sample_packet(sample_buffer)
    else {
        set_error(error, "Sample buffer has no readable data");
        return false;
    };
    let (storage_id, movie) = resolve_track_storage_retained(lock);
    if storage_id == 0 {
        set_error(error, "appendSampleBuffer requires a mediaDataStorage");
        return false;
    }
    let Some(path) = url_file_path(storage_url_of(storage_id)) else {
        counted::release(storage_id);
        set_error(error, "mediaDataStorage URL is not a writable file path");
        return false;
    };
    let written_offset = match append_bytes_to_storage(&path, &bytes) {
        Ok(offset) => offset,
        Err(reason) => {
            counted::release(storage_id);
            set_error(error, &reason);
            return false;
        }
    };
    counted::release(storage_id);
    let duration_seconds = if duration.is_numeric() && duration.seconds() > 0.0 {
        duration.seconds()
    } else {
        1.0 / 30.0
    };
    let (start_cm, shown) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let scale = state.timescale.max(1);
        let media_seconds = state.appended_duration_seconds;
        let start_cm = time_from_seconds(media_seconds, scale);
        let shown = if presentation_time.is_numeric() {
            presentation_time
        } else {
            start_cm
        };
        let duration_ticks = (duration_seconds * f64::from(scale)).round().max(1.0) as u32;
        let ctts_offset = if presentation_time.is_numeric() {
            ((shown.seconds() - media_seconds) * f64::from(scale)).round() as i32
        } else {
            0
        };
        state.sample_table.entries.push(SampleEntry {
            offset: written_offset,
            size: bytes.len() as u32,
            duration: duration_ticks,
            composition_offset: ctts_offset,
            is_sync: true,
        });
        state.appended_duration_seconds = media_seconds + duration_seconds;
        state.modified = true;
        (start_cm, shown)
    };
    mark_movie_modified(movie);
    if !decode_time_out.is_null() {
        unsafe { *decode_time_out = start_cm };
    }
    if !presentation_time_out.is_null() {
        unsafe { *presentation_time_out = shown };
    }
    true
}

extern "C" fn track_insert_media_range(this: Id, _: Sel, media_range: CmTimeRange, target_range: CmTimeRange) -> bool {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return false;
    };
    if !media_range.start.is_numeric()
        || !media_range.duration.is_numeric()
        || !target_range.start.is_numeric()
        || !target_range.duration.is_numeric()
    {
        return false;
    }
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let storage_url_id = if state.media_storage != 0 {
        storage_url_of(state.media_storage)
    } else {
        0
    };
    let record = TrackSegmentRecord::with_source(
        storage_url_id,
        state.track_id,
        CmTimeMapping {
            source: media_range,
            target: target_range,
        },
    );
    insert_record(&mut state.segments, record, target_range.start.seconds());
    state.modified = true;
    true
}

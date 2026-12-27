//! `AVMovieTrack` state, creation helpers, header export, and read-only Objective-C accessors.
//!
//! Used by `super::{fragmented, movie_track_edits, movies, mutable_movies}` to manage tracks
//! inside `AVMovie`, `AVMutableMovie`, and `AVFragmentedMovie`.
//!
//! Uses `super::{movie_header, movie_header_write, movie_track_edits, movies, segments}`,
//! `crate::apple::core_data`, `crate::apple::graphics::geometry`, and `crate::apple::shared`.
//!
//! Main parts, in order: `MovieTrackState` and table, `register`, creation and inspection helpers,
//! and read-only `AVMovieTrack` handlers.

use std::sync::Mutex;

use super::movie_header::TrackDetail;
use super::movie_header_write::MovieHeaderTrack;
use super::movie_samples::TrackSampleTable;
use super::movie_track_edits;
use super::movies::storage_url_of;
use super::segments::{
    make_track_segment, map_track_time, segment_index_for_time, total_duration_seconds, TrackSegmentRecord,
};
use super::{ERROR_DOMAIN, ERROR_UNKNOWN};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Size, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeMapping, CmTimeRange};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const DEFAULT_MOVIE_TIMESCALE: i32 = 600;
const OBJECT_SIZE_WITH_VALUE: usize = 16;

pub(super) struct MovieTrackState {
    pub(super) movie: Id,
    pub(super) track_id: i32,
    pub(super) media_type: String,
    pub(super) timescale: i32,
    pub(super) segments: Vec<TrackSegmentRecord>,
    pub(super) media_storage: Id,
    pub(super) sample_reference_base_url: Id,
    pub(super) alternate_group_id: isize,
    pub(super) enabled: bool,
    pub(super) modified: bool,
    pub(super) language_code: Id,
    pub(super) extended_language_tag: Id,
    pub(super) natural_size: Size,
    pub(super) clean_aperture: Size,
    pub(super) production_aperture: Size,
    pub(super) encoded_pixels: Size,
    pub(super) preferred_transform: Transform,
    pub(super) preferred_volume: f32,
    pub(super) layer: isize,
    pub(super) preferred_chunk_size: isize,
    pub(super) preferred_chunk_duration: CmTime,
    pub(super) preferred_chunk_alignment: isize,
    pub(super) metadata: Id,
    pub(super) appended_duration_seconds: f64,
    pub(super) sample_table: TrackSampleTable,
}

impl Drop for MovieTrackState {
    fn drop(&mut self) {
        counted::release(self.media_storage);
        counted::release(self.sample_reference_base_url);
        counted::release(self.language_code);
        counted::release(self.extended_language_tag);
        counted::release(self.metadata);
    }
}

pub(super) static MOVIE_TRACKS: Kind<Mutex<MovieTrackState>> = Kind::new("AVMovieTrack");

/// Registers `AVMovieTrack` and `AVMutableMovieTrack`.
pub(super) fn register() {
    let movie_track = define_class("AVMovieTrack", "AVAssetTrack", OBJECT_SIZE_WITH_VALUE);
    methods(
        movie_track,
        &[
            ("asset", track_movie as usize),
            ("trackID", track_id as usize),
            ("mediaType", track_media_type as usize),
            ("mediaPresentationTimeRange", track_media_presentation_range as usize),
            ("mediaDecodeTimeRange", track_media_presentation_range as usize),
            ("alternateGroupID", track_alternate_group as usize),
            ("mediaDataStorage", track_media_storage as usize),
            ("segments", track_segments as usize),
            ("segmentForTrackTime:", track_segment_for_time as usize),
            (
                "samplePresentationTimeForTrackTime:",
                track_sample_presentation_time as usize,
            ),
            ("timeRange", track_time_range as usize),
            ("naturalTimeScale", track_timescale as usize),
            ("naturalSize", track_natural_size as usize),
            ("preferredTransform", track_preferred_transform as usize),
            ("preferredVolume", track_preferred_volume as usize),
            ("languageCode", track_language_code as usize),
            ("extendedLanguageTag", track_extended_language as usize),
            ("isEnabled", track_is_enabled as usize),
            ("isModified", track_is_modified as usize),
            ("hasProtectedContent", track_not_protected as usize),
            ("metadata", track_metadata as usize),
        ],
    );

    movie_track_edits::register();
}

/// Allocates a `+1` retained movie track from parsed MP4/MOV `detail`.
pub(super) fn make_from_detail(
    movie: Id,
    detail: &TrackDetail,
    segments: Vec<TrackSegmentRecord>,
    class_name: &str,
) -> Id {
    let track = runtime::alloc_instance(runtime::class_named(class_name));
    let language = detail.language_code.as_deref().map(string::make).unwrap_or(0);
    let extended = detail.extended_language_tag.as_deref().map(string::make).unwrap_or(0);
    let size = Size {
        width: detail.width,
        height: detail.height,
    };
    MOVIE_TRACKS.adopt(
        track,
        Mutex::new(MovieTrackState {
            movie,
            track_id: detail.track_id,
            media_type: detail.media_type.to_string(),
            timescale: detail.timescale.max(1),
            segments,
            media_storage: 0,
            sample_reference_base_url: 0,
            alternate_group_id: isize::from(detail.alternate_group),
            enabled: true,
            modified: false,
            language_code: language,
            extended_language_tag: extended,
            natural_size: size,
            clean_aperture: size,
            production_aperture: size,
            encoded_pixels: size,
            preferred_transform: geometry::IDENTITY,
            preferred_volume: detail.preferred_volume,
            layer: 0,
            preferred_chunk_size: 0,
            preferred_chunk_duration: CmTime::INVALID,
            preferred_chunk_alignment: 0,
            metadata: 0,
            appended_duration_seconds: 0.0,
            sample_table: detail.sample_table.clone(),
        }),
    )
}

/// Allocates a `+1` retained empty `AVMutableMovieTrack`.
pub(super) fn make_mutable_track(
    movie: Id,
    track_id: i32,
    media_type: &str,
    timescale: i32,
    natural_size: Size,
    storage: Id,
) -> Id {
    let track = runtime::alloc_instance(runtime::class_named("AVMutableMovieTrack"));
    MOVIE_TRACKS.adopt(
        track,
        Mutex::new(MovieTrackState {
            movie,
            track_id,
            media_type: media_type.to_string(),
            timescale: timescale.max(1),
            segments: Vec::new(),
            media_storage: counted::retain(storage),
            sample_reference_base_url: 0,
            alternate_group_id: 0,
            enabled: true,
            modified: true,
            language_code: 0,
            extended_language_tag: 0,
            natural_size,
            clean_aperture: natural_size,
            production_aperture: natural_size,
            encoded_pixels: natural_size,
            preferred_transform: geometry::IDENTITY,
            preferred_volume: if media_type == "soun" { 1.0 } else { 0.0 },
            layer: 0,
            preferred_chunk_size: 0,
            preferred_chunk_duration: CmTime::INVALID,
            preferred_chunk_alignment: 0,
            metadata: 0,
            appended_duration_seconds: 0.0,
            sample_table: TrackSampleTable::default(),
        }),
    )
}

/// Duplicates `source_track` onto `target_movie` using `track_class`.
pub(super) fn clone_track(source_track: Id, target_movie: Id, track_class: &str) -> Option<Id> {
    let lock = MOVIE_TRACKS.value(source_track)?;
    let duplicated = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        MovieTrackState {
            movie: target_movie,
            track_id: state.track_id,
            media_type: state.media_type.clone(),
            timescale: state.timescale,
            segments: state.segments.iter().map(TrackSegmentRecord::duplicate).collect(),
            media_storage: counted::retain(state.media_storage),
            sample_reference_base_url: counted::retain(state.sample_reference_base_url),
            alternate_group_id: state.alternate_group_id,
            enabled: state.enabled,
            modified: state.modified,
            language_code: counted::retain(state.language_code),
            extended_language_tag: counted::retain(state.extended_language_tag),
            natural_size: state.natural_size,
            clean_aperture: state.clean_aperture,
            production_aperture: state.production_aperture,
            encoded_pixels: state.encoded_pixels,
            preferred_transform: state.preferred_transform,
            preferred_volume: state.preferred_volume,
            layer: state.layer,
            preferred_chunk_size: state.preferred_chunk_size,
            preferred_chunk_duration: state.preferred_chunk_duration,
            preferred_chunk_alignment: state.preferred_chunk_alignment,
            metadata: counted::retain(state.metadata),
            appended_duration_seconds: state.appended_duration_seconds,
            sample_table: state.sample_table.clone(),
        }
    };
    let track = runtime::alloc_instance(runtime::class_named(track_class));
    Some(MOVIE_TRACKS.adopt(track, Mutex::new(duplicated)))
}

/// Converts a live `AVMovieTrack` into a serializable `MovieHeaderTrack` without sending ObjC messages under locks.
pub(super) fn header_descriptor(track: Id, default_url: Option<&str>) -> Option<MovieHeaderTrack> {
    let lock = MOVIE_TRACKS.value(track)?;
    let snapshot = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let has_media =
            state.segments.iter().any(|record| !record.is_empty()) || !state.sample_table.entries.is_empty();
        if !has_media {
            return None;
        }
        let first_source_url = state
            .segments
            .iter()
            .find(|record| record.source_url != 0)
            .map_or(0, |record| counted::retain(record.source_url));
        (
            counted::retain(state.media_storage),
            first_source_url,
            counted::retain(state.language_code),
            state.track_id.max(1) as u32,
            state.media_type.clone(),
            state.timescale.max(1) as u32,
            state.natural_size.width.max(0.0).round() as u32,
            state.natural_size.height.max(0.0).round() as u32,
            state.preferred_volume,
            state.enabled,
            state.alternate_group_id as i16,
            [
                state.preferred_transform.a,
                state.preferred_transform.b,
                state.preferred_transform.c,
                state.preferred_transform.d,
                state.preferred_transform.tx,
                state.preferred_transform.ty,
            ],
            state.segments.iter().map(|record| record.mapping).collect::<Vec<_>>(),
            state.sample_table.clone(),
        )
    };
    let (
        media_storage,
        first_source_url,
        language_code,
        track_id,
        media_type,
        timescale,
        width,
        height,
        volume,
        enabled,
        alternate_group,
        transform,
        segments,
        sample_table,
    ) = snapshot;
    let storage_location = (media_storage != 0)
        .then(|| storage_url_of(media_storage))
        .and_then(|url| (url != 0).then(|| string::get(runtime::send(url, "absoluteString", &[]))))
        .or_else(|| default_url.map(str::to_string))
        .or_else(|| {
            (first_source_url != 0).then(|| string::get(runtime::send(first_source_url, "absoluteString", &[])))
        });
    let language = if language_code != 0 {
        string::get(language_code)
    } else {
        String::new()
    };
    counted::release(media_storage);
    counted::release(first_source_url);
    counted::release(language_code);
    Some(MovieHeaderTrack {
        track_id,
        media_type,
        timescale,
        width,
        height,
        volume,
        enabled,
        alternate_group,
        language,
        transform,
        segments,
        reference_url: storage_location,
        sample_table,
    })
}

/// Returns the numeric track ID of a movie track.
pub(super) fn track_id_of(track: Id) -> Option<i32> {
    Some(
        MOVIE_TRACKS
            .value(track)?
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .track_id,
    )
}

/// Returns the media type code of a movie track.
pub(super) fn track_media_of(track: Id) -> Option<String> {
    Some(
        MOVIE_TRACKS
            .value(track)?
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .media_type
            .clone(),
    )
}

/// Reports whether a movie track carries any non-empty media segments or sample-table entries.
pub(super) fn track_has_media(track: Id) -> bool {
    let Some(lock) = MOVIE_TRACKS.value(track) else {
        return false;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.segments.iter().any(|record| !record.is_empty()) || !state.sample_table.entries.is_empty()
}

/// Returns the total timeline duration of a movie track in seconds.
pub(super) fn track_duration_seconds(track: Id) -> f64 {
    let Some(lock) = MOVIE_TRACKS.value(track) else {
        return 0.0;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    total_duration_seconds(&state.segments).max(state.appended_duration_seconds)
}

/// Detaches a movie track from its parent movie.
pub(super) fn detach_from_movie(track: Id) {
    if let Some(lock) = MOVIE_TRACKS.value(track) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).movie = 0;
    }
}

/// Inserts a source track range into `target_track`.
pub(super) fn insert_from_source(
    target_track: Id,
    time_range: CmTimeRange,
    source_track: Id,
    start_time: CmTime,
    copy_sample_data: bool,
    error: *mut Id,
) -> bool {
    movie_track_edits::track_insert_range(
        target_track,
        0,
        time_range,
        source_track,
        start_time,
        copy_sample_data,
        error,
    )
}

/// Inserts an empty time range into `track`.
pub(super) fn apply_empty_range(track: Id, time_range: CmTimeRange) {
    movie_track_edits::track_insert_empty(track, 0, time_range);
}

/// Removes `time_range` from `track`.
pub(super) fn apply_remove_range(track: Id, time_range: CmTimeRange) {
    movie_track_edits::track_remove_range(track, 0, time_range);
}

/// Scales `time_range` to `duration` on `track`.
pub(super) fn apply_scale_range(track: Id, time_range: CmTimeRange, duration: CmTime) {
    movie_track_edits::track_scale_range(track, 0, time_range, duration);
}

/// Writes an autoreleased `AVFoundationErrorDomain` error into `error` when non-null.
pub(super) fn set_error(error: *mut Id, message: &str) {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, message);
        unsafe { *error = counted::autorelease(created) };
    }
}

extern "C" fn track_movie(this: Id, _: Sel) -> Id {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).movie
    })
}

extern "C" fn track_id(this: Id, _: Sel) -> i32 {
    track_id_of(this).unwrap_or(0)
}

extern "C" fn track_media_type(this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(&track_media_of(this).unwrap_or_default()))
}

extern "C" fn track_media_presentation_range(this: Id, _: Sel) -> CmTimeRange {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return CmTimeRange::default();
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let scale = state.timescale.max(1);
    let media_seconds: f64 = state
        .segments
        .iter()
        .filter(|record| !record.is_empty())
        .map(|record| record.mapping.source.duration.seconds().max(0.0))
        .sum();
    let total = media_seconds.max(state.appended_duration_seconds);
    CmTimeRange {
        start: CmTime::new(0, scale),
        duration: time_from_seconds(total, scale),
    }
}

extern "C" fn track_alternate_group(this: Id, _: Sel) -> isize {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .alternate_group_id
    })
}

extern "C" fn track_media_storage(this: Id, _: Sel) -> Id {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .media_storage
    })
}

extern "C" fn track_segments(this: Id, _: Sel) -> Id {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items: Vec<Id> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .segments
        .iter()
        .map(|record| make_track_segment(record.mapping))
        .collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn track_segment_for_time(this: Id, _: Sel, track_time: CmTime) -> Id {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return 0;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mappings: Vec<CmTimeMapping> = state.segments.iter().map(|record| record.mapping).collect();
    let Some(index) = segment_index_for_time(&mappings, track_time) else {
        return 0;
    };
    counted::autorelease(make_track_segment(state.segments[index].mapping))
}

extern "C" fn track_sample_presentation_time(this: Id, _: Sel, track_time: CmTime) -> CmTime {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return CmTime::INVALID;
    };
    let mappings: Vec<CmTimeMapping> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .segments
        .iter()
        .map(|record| record.mapping)
        .collect();
    map_track_time(&mappings, track_time)
}

extern "C" fn track_time_range(this: Id, _: Sel) -> CmTimeRange {
    let Some(lock) = MOVIE_TRACKS.value(this) else {
        return CmTimeRange::default();
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let scale = state.timescale.max(1);
    let total = total_duration_seconds(&state.segments).max(state.appended_duration_seconds);
    CmTimeRange {
        start: CmTime::new(0, scale),
        duration: time_from_seconds(total, scale),
    }
}

/// Returns the media timescale of an `AVMovieTrack` / `AVMutableMovieTrack`.
pub(super) extern "C" fn track_timescale(this: Id, _: Sel) -> i32 {
    MOVIE_TRACKS.value(this).map_or(DEFAULT_MOVIE_TIMESCALE, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).timescale
    })
}

extern "C" fn track_natural_size(this: Id, _: Sel) -> Size {
    MOVIE_TRACKS.value(this).map_or_else(Size::default, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .natural_size
    })
}

extern "C" fn track_preferred_transform(this: Id, _: Sel) -> Transform {
    MOVIE_TRACKS.value(this).map_or(geometry::IDENTITY, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_transform
    })
}

extern "C" fn track_preferred_volume(this: Id, _: Sel) -> f32 {
    MOVIE_TRACKS.value(this).map_or(1.0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_volume
    })
}

extern "C" fn track_language_code(this: Id, _: Sel) -> Id {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .language_code
    })
}

extern "C" fn track_extended_language(this: Id, _: Sel) -> Id {
    MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extended_language_tag
    })
}

extern "C" fn track_is_enabled(this: Id, _: Sel) -> bool {
    MOVIE_TRACKS
        .value(this)
        .is_some_and(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).enabled)
}

extern "C" fn track_is_modified(this: Id, _: Sel) -> bool {
    MOVIE_TRACKS
        .value(this)
        .is_some_and(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).modified)
}

extern "C" fn track_not_protected(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn track_metadata(this: Id, _: Sel) -> Id {
    let stored = MOVIE_TRACKS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).metadata
    });
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

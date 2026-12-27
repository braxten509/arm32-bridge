//! `AVCompositionTrack` and `AVMutableCompositionTrack` timeline track classes.
//!
//! Used by `super::compositions` to store per-track segment lists, metadata properties, and
//! segment editing operations (insert, empty range, remove, scale, and validation).
//!
//! Uses `super::{compositions, segments, tracks}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: track state table, `register`, composition-side helpers, read-only track
//! property handlers, and mutable track editing handlers.

use std::sync::Mutex;

use super::composition_sources;
use super::compositions::{make_error, note_primary_source_url, DEFAULT_TIMESCALE};
use super::segments::{
    insert_record, make_composition_segment, map_track_time, record_from_segment, remove_range, scale_range,
    segment_index_for_time, total_duration_seconds, validate_records, TrackSegmentRecord,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Size, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeMapping, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::return_false;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_SIZE_WITH_VALUE: usize = 16;

struct CompositionTrackState {
    composition: Id,
    track_id: i32,
    media_type: String,
    segments: Vec<TrackSegmentRecord>,
    /// Unless set, that of the first film put in.
    natural_time_scale: Option<i32>,
    language_code: Id,
    extended_language_tag: Id,
    preferred_transform: Transform,
    preferred_volume: f32,
    enabled: bool,
}

impl Drop for CompositionTrackState {
    fn drop(&mut self) {
        counted::release(self.language_code);
        counted::release(self.extended_language_tag);
    }
}

static COMPOSITION_TRACKS: Kind<Mutex<CompositionTrackState>> = Kind::new("AVCompositionTrack");

/// Registers `AVCompositionTrack` and `AVMutableCompositionTrack`.
pub(super) fn register() {
    let composition_track = define_class("AVCompositionTrack", "AVAssetTrack", OBJECT_SIZE_WITH_VALUE);
    methods(
        composition_track,
        &[
            ("asset", track_asset as usize),
            ("trackID", track_id as usize),
            ("mediaType", track_media_type as usize),
            ("segments", track_segments as usize),
            ("segmentForTrackTime:", track_segment_for_time as usize),
            (
                "samplePresentationTimeForTrackTime:",
                track_sample_presentation_time as usize,
            ),
            ("timeRange", track_time_range as usize),
            ("naturalTimeScale", track_time_scale as usize),
            ("naturalSize", track_natural_size as usize),
            ("preferredTransform", track_preferred_transform as usize),
            ("preferredVolume", track_preferred_volume as usize),
            ("languageCode", track_language_code as usize),
            ("extendedLanguageTag", track_extended_language as usize),
            ("isEnabled", track_is_enabled as usize),
            ("formatDescriptionReplacements", track_empty_array as usize),
            ("formatDescriptions", composition_sources::formats as usize),
            ("nominalFrameRate", composition_sources::frame_rate as usize),
            ("estimatedDataRate", composition_sources::data_rate as usize),
            ("minFrameDuration", composition_sources::shortest_frame as usize),
            ("isSelfContained", return_false as usize),
        ],
    );

    let mutable_track = define_class(
        "AVMutableCompositionTrack",
        "AVCompositionTrack",
        OBJECT_SIZE_WITH_VALUE,
    );
    methods(
        mutable_track,
        &[
            ("setSegments:", track_set_segments as usize),
            ("insertTimeRange:ofTrack:atTime:error:", insert_track_range as usize),
            ("insertTimeRanges:ofTracks:atTime:error:", insert_track_ranges as usize),
            ("insertEmptyTimeRange:", track_insert_empty as usize),
            ("removeTimeRange:", track_remove_range as usize),
            ("scaleTimeRange:toDuration:", track_scale_range as usize),
            ("validateTrackSegments:error:", track_validate_segments as usize),
            ("setNaturalTimeScale:", track_set_time_scale as usize),
            ("setPreferredTransform:", track_set_preferred_transform as usize),
            ("setPreferredVolume:", track_set_preferred_volume as usize),
            ("setLanguageCode:", track_set_language_code as usize),
            ("setExtendedLanguageTag:", track_set_extended_language as usize),
            ("setEnabled:", track_set_enabled as usize),
        ],
    );
}

/// Creates a new composition track instance owned by `composition` (+1 retained).
pub(super) fn create_track_object(composition: Id, track_id: i32, media_type: &str, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableCompositionTrack"
    } else {
        "AVCompositionTrack"
    };
    let track = runtime::alloc_instance(runtime::class_named(class_name));
    COMPOSITION_TRACKS.adopt(
        track,
        Mutex::new(CompositionTrackState {
            composition,
            track_id,
            media_type: media_type.to_string(),
            segments: Vec::new(),
            natural_time_scale: None,
            language_code: 0,
            extended_language_tag: 0,
            preferred_transform: geometry::IDENTITY,
            preferred_volume: 1.0,
            enabled: true,
        }),
    )
}

/// Clones `source_track` onto `target_composition` (+1 retained).
pub(super) fn clone_track(source_track: Id, target_composition: Id, mutable: bool) -> Option<Id> {
    let track_lock = COMPOSITION_TRACKS.value(source_track)?;
    let cloned_state = {
        let state = track_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        CompositionTrackState {
            composition: target_composition,
            track_id: state.track_id,
            media_type: state.media_type.clone(),
            segments: state.segments.iter().map(TrackSegmentRecord::duplicate).collect(),
            natural_time_scale: state.natural_time_scale,
            language_code: counted::retain(state.language_code),
            extended_language_tag: counted::retain(state.extended_language_tag),
            preferred_transform: state.preferred_transform,
            preferred_volume: state.preferred_volume,
            enabled: state.enabled,
        }
    };
    let track_class = if mutable {
        "AVMutableCompositionTrack"
    } else {
        "AVCompositionTrack"
    };
    let new_track = runtime::alloc_instance(runtime::class_named(track_class));
    Some(COMPOSITION_TRACKS.adopt(new_track, Mutex::new(cloned_state)))
}

/// Returns the numeric track ID of a composition track.
pub(super) fn track_id_of(track: Id) -> Option<i32> {
    COMPOSITION_TRACKS
        .value(track)
        .map(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).track_id)
}

/// Returns the media type code of a composition track.
pub(super) fn track_media_type_of(track: Id) -> Option<String> {
    COMPOSITION_TRACKS.value(track).map(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .media_type
            .clone()
    })
}

/// Returns the total timeline duration of a composition track in seconds.
pub(super) fn track_duration_of(track: Id) -> f64 {
    COMPOSITION_TRACKS.value(track).map_or(0.0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        total_duration_seconds(&state.segments)
    })
}

/// Returns the natural display size of a composition track.
pub(super) fn track_natural_size_of(track: Id) -> Size {
    composition_sources::size_of_sources(track)
}

/// Returns duplicated segment records for a composition track.
pub(super) fn track_segments_snapshot(track: Id) -> Option<Vec<TrackSegmentRecord>> {
    let lock = COMPOSITION_TRACKS.value(track)?;
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(state.segments.iter().map(TrackSegmentRecord::duplicate).collect())
}

/// Returns whether a composition track is enabled.
pub(super) fn track_enabled_of(track: Id) -> bool {
    COMPOSITION_TRACKS
        .value(track)
        .is_some_and(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).enabled)
}

/// Detaches `track` from its owning composition.
pub(super) fn detach_track(track: Id) {
    if let Some(track_lock) = COMPOSITION_TRACKS.value(track) {
        track_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .composition = 0;
    }
}

extern "C" fn track_asset(this: Id, _: Sel) -> Id {
    COMPOSITION_TRACKS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).composition
    })
}

extern "C" fn track_id(this: Id, _: Sel) -> i32 {
    track_id_of(this).unwrap_or(0)
}

extern "C" fn track_media_type(this: Id, _: Sel) -> Id {
    let name = track_media_type_of(this).unwrap_or_default();
    counted::autorelease(string::make(&name))
}

extern "C" fn track_segments(this: Id, _: Sel) -> Id {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let segments: Vec<Id> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .segments
        .iter()
        .map(make_composition_segment)
        .collect();
    let array = collections::array_autoreleased(&segments);
    for segment in segments {
        counted::release(segment);
    }
    array
}

extern "C" fn track_set_segments(this: Id, _: Sel, segments_array: Id) {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        return;
    };
    let records: Vec<TrackSegmentRecord> = collections::array_items(segments_array)
        .into_iter()
        .filter_map(record_from_segment)
        .collect();
    if validate_records(&records).is_ok() {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).segments = records;
    }
}

extern "C" fn track_segment_for_time(this: Id, _: Sel, track_time: CmTime) -> Id {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        return 0;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mappings: Vec<CmTimeMapping> = state.segments.iter().map(|record| record.mapping).collect();
    let Some(index) = segment_index_for_time(&mappings, track_time) else {
        return 0;
    };
    counted::autorelease(make_composition_segment(&state.segments[index]))
}

extern "C" fn track_sample_presentation_time(this: Id, _: Sel, track_time: CmTime) -> CmTime {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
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
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        return CmTimeRange::default();
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.segments.is_empty() {
        return composition_sources::NO_RANGE;
    }
    let scale = state.natural_time_scale.unwrap_or(DEFAULT_TIMESCALE);
    let total = total_duration_seconds(&state.segments);
    CmTimeRange {
        start: CmTime::new(0, scale),
        duration: time_from_seconds(total, scale),
    }
}

extern "C" fn track_time_scale(this: Id, _: Sel) -> i32 {
    COMPOSITION_TRACKS.value(this).map_or(DEFAULT_TIMESCALE, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .natural_time_scale
            .unwrap_or(DEFAULT_TIMESCALE)
    })
}

extern "C" fn track_set_time_scale(this: Id, _: Sel, scale: i32) {
    if scale > 0 {
        if let Some(lock) = COMPOSITION_TRACKS.value(this) {
            lock.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .natural_time_scale = Some(scale);
        }
    }
}

extern "C" fn track_natural_size(this: Id, _: Sel) -> Size {
    track_natural_size_of(this)
}

extern "C" fn track_preferred_transform(this: Id, _: Sel) -> Transform {
    COMPOSITION_TRACKS.value(this).map_or(geometry::IDENTITY, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_transform
    })
}

extern "C" fn track_set_preferred_transform(this: Id, _: Sel, transform: Transform) {
    if let Some(lock) = COMPOSITION_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_transform = transform;
    }
}

extern "C" fn track_preferred_volume(this: Id, _: Sel) -> f32 {
    COMPOSITION_TRACKS.value(this).map_or(1.0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_volume
    })
}

extern "C" fn track_set_preferred_volume(this: Id, _: Sel, volume: f32) {
    if let Some(lock) = COMPOSITION_TRACKS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred_volume = volume;
    }
}

extern "C" fn track_language_code(this: Id, _: Sel) -> Id {
    COMPOSITION_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .language_code
    })
}

extern "C" fn track_set_language_code(this: Id, _: Sel, code: Id) {
    if let Some(lock) = COMPOSITION_TRACKS.value(this) {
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

extern "C" fn track_extended_language(this: Id, _: Sel) -> Id {
    COMPOSITION_TRACKS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extended_language_tag
    })
}

extern "C" fn track_set_extended_language(this: Id, _: Sel, tag: Id) {
    if let Some(lock) = COMPOSITION_TRACKS.value(this) {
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

extern "C" fn track_is_enabled(this: Id, _: Sel) -> bool {
    COMPOSITION_TRACKS
        .value(this)
        .is_some_and(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).enabled)
}

extern "C" fn track_set_enabled(this: Id, _: Sel, enabled: bool) {
    if let Some(lock) = COMPOSITION_TRACKS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).enabled = enabled;
    }
}

extern "C" fn track_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

/// Inserts a source track's time range into a mutable composition track at `start_time`.
pub(super) extern "C" fn insert_track_range(
    this: Id,
    _: Sel,
    time_range: CmTimeRange,
    source_track: Id,
    start_time: CmTime,
    error: *mut Id,
) -> bool {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        make_error(error, "Composition track is not initialized");
        return false;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() || !start_time.is_numeric() {
        make_error(error, "Invalid time range or start time");
        return false;
    }
    if time_range.duration.seconds() <= 0.0 {
        make_error(error, "Nothing to insert");
        return false;
    }
    if source_track == 0 {
        track_insert_empty(
            this,
            0,
            CmTimeRange {
                start: start_time,
                duration: time_range.duration,
            },
        );
        return true;
    }
    let source_asset = runtime::send(source_track, "asset", &[]);
    let source_track_id = runtime::send(source_track, "trackID", &[]) as i32;
    let source_scale = runtime::send(source_track, "naturalTimeScale", &[]) as i32;
    let source_url = if source_asset != 0 {
        property_get(source_asset, "url").unwrap_or(0) as Id
    } else {
        0
    };
    let composition = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.natural_time_scale.is_none() && source_scale > 0 {
            state.natural_time_scale = Some(source_scale);
        }
        let target = CmTimeRange {
            start: start_time,
            duration: time_range.duration,
        };
        let record = TrackSegmentRecord::with_source(
            source_url,
            source_track_id,
            CmTimeMapping {
                source: time_range,
                target,
            },
        );
        insert_record(&mut state.segments, record, start_time.seconds());
        state.composition
    };
    note_primary_source_url(composition, source_asset);
    property_set(composition, "tracks", 0);
    true
}

extern "C" fn insert_track_ranges(
    this: Id,
    _: Sel,
    ranges_array: Id,
    tracks_array: Id,
    start_time: CmTime,
    error: *mut Id,
) -> bool {
    let range_values = collections::array_items(ranges_array);
    let source_tracks = collections::array_items(tracks_array);
    if range_values.len() != source_tracks.len() {
        make_error(error, "Mismatched time ranges and tracks arrays");
        return false;
    }
    let selector = runtime::sel("CMTimeRangeValue");
    let mut cursor = start_time.seconds().max(0.0);
    for (range_value, source_track) in range_values.into_iter().zip(source_tracks) {
        let Some(implementation) = runtime::imp_for(range_value, selector) else {
            make_error(error, "Time range list contains non-NSValue entry");
            return false;
        };
        let read_range: extern "C" fn(Id, Sel) -> CmTimeRange = unsafe { std::mem::transmute(implementation) };
        let range = read_range(range_value, selector);
        let at = time_from_seconds(cursor, DEFAULT_TIMESCALE);
        if !insert_track_range(this, 0, range, source_track, at, error) {
            return false;
        }
        cursor += range.duration.seconds().max(0.0);
    }
    true
}

/// Inserts an empty segment covering `time_range` on a mutable composition track.
pub(super) extern "C" fn track_insert_empty(this: Id, _: Sel, time_range: CmTimeRange) {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
        return;
    };
    if !time_range.start.is_numeric() || !time_range.duration.is_numeric() {
        return;
    }
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let empty = TrackSegmentRecord::empty(time_range);
    insert_record(&mut state.segments, empty, time_range.start.seconds());
}

/// Removes `time_range` from a mutable composition track and shifts later segments earlier.
pub(super) extern "C" fn track_remove_range(this: Id, _: Sel, time_range: CmTimeRange) {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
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
}

/// Scales `time_range` to `duration` on a mutable composition track.
pub(super) extern "C" fn track_scale_range(this: Id, _: Sel, time_range: CmTimeRange, duration: CmTime) {
    let Some(lock) = COMPOSITION_TRACKS.value(this) else {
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
}

extern "C" fn track_validate_segments(_this: Id, _: Sel, segments_array: Id, error: *mut Id) -> bool {
    let records: Vec<TrackSegmentRecord> = collections::array_items(segments_array)
        .into_iter()
        .filter_map(record_from_segment)
        .collect();
    match validate_records(&records) {
        Ok(()) => true,
        Err(reason) => {
            make_error(error, reason);
            false
        }
    }
}

//! `AVComposition` and `AVMutableComposition` timeline classes.
//!
//! Used by `super::register` and `super::writer::planning` to assemble editable multi-track film
//! timelines with segment insertion, removal, empty ranges, and time scaling.
//!
//! Uses `super::{composition_tracks, tracks}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: state table, `register`, shared composition helpers, and Objective-C
//! handlers for `AVComposition` and `AVMutableComposition`.

use std::sync::Mutex;

use super::composition_tracks::{
    self, clone_track, create_track_object, detach_track, insert_track_range, track_duration_of, track_enabled_of,
    track_id_of, track_insert_empty, track_media_type_of, track_natural_size_of, track_remove_range, track_scale_range,
    track_segments_snapshot,
};
use super::segments::TrackSegmentRecord;
use super::tracks::asset_tracks;
use super::{AUDIO, ERROR_DOMAIN, ERROR_UNKNOWN, VIDEO};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::media::core_video::{
    time_from_seconds, CmTime, CmTimeRange, TIME_INDEFINITE, TIME_POSITIVE_INFINITY, TIME_VALID,
};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_held};
use crate::apple::shared::stubs::return_true;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const DEFAULT_TIMESCALE: i32 = 600;
const OBJECT_SIZE_WITH_VALUE: usize = 16;

struct CompositionState {
    tracks: Vec<Id>,
    natural_size: Size,
    options: Id,
    next_track_id: i32,
}

impl Drop for CompositionState {
    fn drop(&mut self) {
        for track in self.tracks.drain(..) {
            counted::release(track);
        }
        counted::release(self.options);
    }
}

static COMPOSITIONS: Kind<Mutex<CompositionState>> = Kind::new("AVComposition");

/// Registers `AVComposition`, `AVMutableComposition`, and their track classes.
pub(crate) fn register() {
    let composition = define_class("AVComposition", "AVAsset", OBJECT_SIZE_WITH_VALUE);
    methods(
        composition,
        &[
            ("init", composition_init as usize),
            ("tracks", composition_tracks as usize),
            ("trackWithTrackID:", composition_track_with_id as usize),
            ("tracksWithMediaType:", composition_tracks_with_type as usize),
            ("duration", composition_duration as usize),
            ("naturalSize", composition_natural_size as usize),
            // Even without a track.
            ("isPlayable", return_true as usize),
            ("isReadable", return_true as usize),
            ("isExportable", return_true as usize),
            ("isComposable", return_true as usize),
            ("URLAssetInitializationOptions", composition_options as usize),
            ("copyWithZone:", composition_copy as usize),
            ("mutableCopyWithZone:", composition_mutable_copy as usize),
        ],
    );

    let mutable_composition = define_class("AVMutableComposition", "AVComposition", OBJECT_SIZE_WITH_VALUE);
    class_methods(
        mutable_composition,
        &[
            ("composition", mutable_composition_make as usize),
            (
                "compositionWithURLAssetInitializationOptions:",
                mutable_composition_make_options as usize,
            ),
        ],
    );
    methods(
        mutable_composition,
        &[
            ("setNaturalSize:", composition_set_natural_size as usize),
            ("addMutableTrackWithMediaType:preferredTrackID:", add_track as usize),
            ("removeTrack:", remove_track as usize),
            ("mutableTrackCompatibleWithTrack:", compatible_track as usize),
            ("insertTimeRange:ofAsset:atTime:error:", insert_asset_range as usize),
            ("insertEmptyTimeRange:", composition_insert_empty as usize),
            ("removeTimeRange:", composition_remove_range as usize),
            ("scaleTimeRange:toDuration:", composition_scale_range as usize),
        ],
    );

    composition_tracks::register();
}

/// One resolved audio segment in a composition track timeline.
#[derive(Clone, Debug)]
pub(in crate::apple::media) struct AudioSegmentClip {
    pub(in crate::apple::media) source_path: Option<String>,
    pub(in crate::apple::media) source_start_seconds: f64,
    pub(in crate::apple::media) source_duration_seconds: f64,
    pub(in crate::apple::media) target_start_seconds: f64,
    pub(in crate::apple::media) target_duration_seconds: f64,
}

/// One resolved video segment in a composition track timeline.
#[derive(Clone, Debug)]
pub(in crate::apple::media) struct VideoSegmentClip {
    pub(in crate::apple::media) source_path: Option<String>,
    pub(in crate::apple::media) source_track_id: i32,
    pub(in crate::apple::media) source_start_seconds: f64,
    pub(in crate::apple::media) source_duration_seconds: f64,
    pub(in crate::apple::media) target_start_seconds: f64,
    pub(in crate::apple::media) target_duration_seconds: f64,
}

/// Returns the total timeline duration of an `AVComposition` in seconds.
pub(in crate::apple::media) fn composition_duration_seconds(asset: Id) -> f64 {
    let Some(lock) = COMPOSITIONS.value(asset) else {
        return 0.0;
    };
    let list = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    list.into_iter().map(track_duration_of).fold(0.0, f64::max)
}

/// Reports whether `asset` is an `AVComposition` / `AVMutableComposition`.
pub(in crate::apple::media) fn is_composition(asset: Id) -> bool {
    asset != 0 && COMPOSITIONS.value(asset).is_some()
}

/// Returns the resolved audio segments for the first enabled audio track on a composition, if any.
pub(in crate::apple::media) fn composition_audio_segments(asset: Id) -> Option<Vec<AudioSegmentClip>> {
    let tracks = composition_tracks_for_media(asset, AUDIO)?;
    let first = *tracks.first()?;
    let records = track_segments_snapshot(first)?;
    Some(records.iter().map(audio_clip_from_record).collect())
}

/// Returns the resolved audio segments for a specific `AVCompositionTrack`.
pub(super) fn audio_segments_for_track(track: Id) -> Option<Vec<AudioSegmentClip>> {
    let records = track_segments_snapshot(track)?;
    Some(records.iter().map(audio_clip_from_record).collect())
}

/// Returns the resolved video segments for a specific `AVCompositionTrack`.
pub(super) fn video_segments_for_track(track: Id) -> Option<Vec<VideoSegmentClip>> {
    let records = track_segments_snapshot(track)?;
    Some(records.iter().map(video_clip_from_record).collect())
}

/// Returns the track IDs of all enabled video tracks in a composition.
pub(super) fn composition_video_track_ids(asset: Id) -> Vec<i32> {
    composition_tracks_for_media(asset, VIDEO)
        .unwrap_or_default()
        .into_iter()
        .filter_map(track_id_of)
        .collect()
}

/// Resolves a composition timeline timestamp for a specific `wanted_track_id` (or the first video track if <= 0).
pub(super) fn resolve_composition_video_time_for_track(
    asset: Id,
    wanted_track_id: i32,
    timeline_seconds: f64,
) -> Option<Option<(String, i32, f64)>> {
    let tracks = composition_tracks_for_media(asset, VIDEO)?;
    let chosen = if wanted_track_id > 0 {
        tracks
            .into_iter()
            .find(|&track| track_id_of(track) == Some(wanted_track_id))
    } else {
        tracks.into_iter().next()
    };
    let Some(track) = chosen else {
        return Some(None);
    };
    let records = track_segments_snapshot(track)?;
    for record in &records {
        let target_start = record.mapping.target.start.seconds().max(0.0);
        let target_dur = record.mapping.target.duration.seconds().max(0.0);
        if timeline_seconds >= target_start && timeline_seconds < target_start + target_dur {
            if record.is_empty() {
                return Some(None);
            }
            let path = url_path_of(record.source_url)?;
            let ratio = if target_dur > 0.0 {
                ((timeline_seconds - target_start) / target_dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let source_time = record.mapping.source.start.seconds().max(0.0)
                + ratio * record.mapping.source.duration.seconds().max(0.0);
            return Some(Some((path, record.source_track_id, source_time)));
        }
    }
    Some(None)
}

/// Resolves a composition timeline timestamp to `(source_path, source_track_id, source_seconds)`.
///
/// Returns `None` if `asset` is not a composition, `Some(None)` if `timeline_seconds` falls in an
/// empty gap or past the end, and `Some(Some(...))` when mapped to a concrete source frame time.
pub(in crate::apple::media) fn resolve_composition_video_time(
    asset: Id,
    timeline_seconds: f64,
) -> Option<Option<(String, i32, f64)>> {
    resolve_composition_video_time_for_track(asset, 0, timeline_seconds)
}

/// Reports whether a composition contains edits (multiple clips, gaps, non-zero offset, or rate scaling).
pub(in crate::apple::media) fn composition_is_edited(asset: Id) -> bool {
    let Some(lock) = COMPOSITIONS.value(asset) else {
        return false;
    };
    let tracks = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    if tracks.is_empty() {
        return true;
    }
    for track in tracks {
        let Some(records) = track_segments_snapshot(track) else {
            continue;
        };
        if records.len() != 1 {
            return true;
        }
        let seg = &records[0];
        if seg.is_empty() {
            return true;
        }
        if seg.mapping.source.start.seconds().abs() > 1e-3 {
            return true;
        }
        if (seg.mapping.source.duration.seconds() - seg.mapping.target.duration.seconds()).abs() > 1e-3 {
            return true;
        }
    }
    false
}

/// Verifies that every non-empty segment in `asset` points to a readable local source file.
pub(in crate::apple::media) fn composition_validate_sources(asset: Id) -> Result<(), &'static str> {
    let Some(lock) = COMPOSITIONS.value(asset) else {
        return Ok(());
    };
    let tracks = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        let Some(records) = track_segments_snapshot(track) else {
            continue;
        };
        for record in &records {
            if record.is_empty() {
                continue;
            }
            let Some(path) = url_path_of(record.source_url) else {
                return Err("Composition segment is missing a local source file");
            };
            if std::fs::File::open(&path).is_err() {
                return Err("Composition segment source file cannot be opened");
            }
        }
    }
    Ok(())
}

fn composition_tracks_for_media(asset: Id, media_type: &str) -> Option<Vec<Id>> {
    let lock = COMPOSITIONS.value(asset)?;
    let list = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    Some(
        list.into_iter()
            .filter(|&track| track_enabled_of(track) && track_media_type_of(track).as_deref() == Some(media_type))
            .collect(),
    )
}

pub(super) fn url_path_of(url: Id) -> Option<String> {
    if url == 0 || !runtime::responds(url, "path") {
        return None;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    (!path.is_empty()).then_some(path)
}

fn audio_clip_from_record(record: &TrackSegmentRecord) -> AudioSegmentClip {
    let source_path = if record.is_empty() {
        None
    } else {
        url_path_of(record.source_url)
    };
    AudioSegmentClip {
        source_path,
        source_start_seconds: record.mapping.source.start.seconds().max(0.0),
        source_duration_seconds: record.mapping.source.duration.seconds().max(0.0),
        target_start_seconds: record.mapping.target.start.seconds().max(0.0),
        target_duration_seconds: record.mapping.target.duration.seconds().max(0.0),
    }
}

fn video_clip_from_record(record: &TrackSegmentRecord) -> VideoSegmentClip {
    let source_path = if record.is_empty() {
        None
    } else {
        url_path_of(record.source_url)
    };
    VideoSegmentClip {
        source_path,
        source_track_id: record.source_track_id,
        source_start_seconds: record.mapping.source.start.seconds().max(0.0),
        source_duration_seconds: record.mapping.source.duration.seconds().max(0.0),
        target_start_seconds: record.mapping.target.start.seconds().max(0.0),
        target_duration_seconds: record.mapping.target.duration.seconds().max(0.0),
    }
}

/// Ensures `composition` has an initialized `CompositionState` and returns its lock.
fn ensure_composition(composition: Id) -> &'static Mutex<CompositionState> {
    if let Some(lock) = COMPOSITIONS.value(composition) {
        return lock;
    }
    COMPOSITIONS.adopt(
        composition,
        Mutex::new(CompositionState {
            tracks: Vec::new(),
            natural_size: Size::default(),
            options: 0,
            next_track_id: 1,
        }),
    );
    COMPOSITIONS.value(composition).expect("composition state just adopted")
}

/// Writes an autoreleased `AVFoundationErrorDomain` error into `error` when non-null.
pub(super) fn make_error(error: *mut Id, message: &str) {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, message);
        unsafe { *error = counted::autorelease(created) };
    }
}

/// Allocates a unique track ID on `composition`, attaches a new track, and returns it (+1).
fn add_track_to_composition(composition: Id, media_type: &str, preferred_id: i32, mutable: bool) -> Id {
    let lock = ensure_composition(composition);
    let track_id = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let taken: Vec<i32> = state.tracks.iter().copied().filter_map(track_id_of).collect();
        if preferred_id > 0 && !taken.contains(&preferred_id) {
            preferred_id
        } else {
            while taken.contains(&state.next_track_id) {
                state.next_track_id += 1;
            }
            let assigned = state.next_track_id;
            state.next_track_id += 1;
            assigned
        }
    };
    let track = create_track_object(composition, track_id, media_type, mutable);
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.tracks.push(counted::retain(track));
    track
}

/// Records the first source asset URL on `composition` so players and readers can open it.
pub(super) fn note_primary_source_url(composition: Id, source_asset: Id) {
    if composition == 0 || source_asset == 0 {
        return;
    }
    let source_url = property_get(source_asset, "url").unwrap_or(0) as Id;
    if source_url != 0 && property_get(composition, "url").unwrap_or(0) == 0 {
        property_set_held(composition, "url", source_url);
        if let Some(loader) = property_get(source_asset, "resourceLoader") {
            property_set_held(composition, "resourceLoader", loader as Id);
        }
    }
}

fn clone_composition(source: Id, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableComposition"
    } else {
        "AVComposition"
    };
    let target = runtime::alloc_instance(runtime::class_named(class_name));
    let source_lock = ensure_composition(source);
    let (natural_size, options, source_tracks) = {
        let state = source_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.natural_size, counted::retain(state.options), state.tracks.clone())
    };
    COMPOSITIONS.adopt(
        target,
        Mutex::new(CompositionState {
            tracks: Vec::new(),
            natural_size,
            options,
            next_track_id: 1,
        }),
    );
    if let Some(url) = property_get(source, "url") {
        if url != 0 {
            property_set_held(target, "url", url as Id);
        }
    }
    for source_track in source_tracks {
        if let Some(new_track) = clone_track(source_track, target, mutable) {
            ensure_composition(target)
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .tracks
                .push(new_track);
        }
    }
    target
}

extern "C" fn composition_init(this: Id, _: Sel) -> Id {
    ensure_composition(this);
    this
}

extern "C" fn mutable_composition_make(class: Class, _: Sel) -> Id {
    let instance = runtime::alloc_instance(class);
    ensure_composition(instance);
    counted::autorelease(instance)
}

extern "C" fn mutable_composition_make_options(class: Class, _: Sel, options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let copied = if options != 0 {
        runtime::send(options, "copy", &[])
    } else {
        0
    };
    COMPOSITIONS.adopt(
        instance,
        Mutex::new(CompositionState {
            tracks: Vec::new(),
            natural_size: Size::default(),
            options: copied,
            next_track_id: 1,
        }),
    );
    counted::autorelease(instance)
}

extern "C" fn composition_tracks(this: Id, _: Sel) -> Id {
    let list = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    collections::array_autoreleased(&list)
}

extern "C" fn composition_track_with_id(this: Id, _: Sel, wanted_id: i32) -> Id {
    let list = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    list.into_iter()
        .find(|&track| track_id_of(track) == Some(wanted_id))
        .unwrap_or(0)
}

extern "C" fn composition_tracks_with_type(this: Id, _: Sel, media: Id) -> Id {
    let wanted = string::get(media);
    let list: Vec<Id> = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .iter()
        .copied()
        .filter(|&track| track_media_type_of(track).as_deref() == Some(wanted.as_str()))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn composition_duration(this: Id, _: Sel) -> CmTime {
    let list = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    let mut max_seconds = 0.0f64;
    for track in list {
        let length = track_duration_of(track);
        if length.is_nan() {
            return CmTime::INDEFINITE;
        }
        max_seconds = max_seconds.max(length);
    }
    time_from_seconds(max_seconds, DEFAULT_TIMESCALE)
}

extern "C" fn composition_natural_size(this: Id, _: Sel) -> Size {
    let state = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.natural_size.width > 0.0 || state.natural_size.height > 0.0 {
        return state.natural_size;
    }
    let tracks = state.tracks.clone();
    drop(state);
    for track in tracks {
        if track_media_type_of(track).as_deref() == Some(VIDEO) {
            let size = track_natural_size_of(track);
            if size.width > 0.0 || size.height > 0.0 {
                return size;
            }
        }
    }
    Size::default()
}

extern "C" fn composition_set_natural_size(this: Id, _: Sel, size: Size) {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .natural_size = size;
}

extern "C" fn composition_options(this: Id, _: Sel) -> Id {
    ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .options
}

extern "C" fn composition_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_composition(this, false)
}

extern "C" fn composition_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_composition(this, true)
}

extern "C" fn add_track(this: Id, _: Sel, kind: Id, preferred_id: i32) -> Id {
    let media_type = string::get(kind);
    let track = add_track_to_composition(this, &media_type, preferred_id, true);
    counted::autorelease(track)
}

extern "C" fn remove_track(this: Id, _: Sel, track: Id) {
    if track == 0 {
        return;
    }
    let removed = {
        let lock = ensure_composition(this);
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = state.tracks.len();
        state.tracks.retain(|&existing| existing != track);
        state.tracks.len() < before
    };
    if removed {
        detach_track(track);
        counted::release(track);
    }
}

extern "C" fn compatible_track(this: Id, _: Sel, source_track: Id) -> Id {
    if source_track == 0 {
        return 0;
    }
    let wanted_media = string::get(runtime::send(source_track, "mediaType", &[]));
    let list = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    list.into_iter()
        .find(|&track| track_media_type_of(track).as_deref() == Some(wanted_media.as_str()))
        .unwrap_or(0)
}

extern "C" fn insert_asset_range(
    this: Id,
    _: Sel,
    time_range: CmTimeRange,
    asset: Id,
    start_time: CmTime,
    error: *mut Id,
) -> bool {
    let duration_allowed = time_range.duration.is_numeric()
        || (time_range.duration.flags & TIME_VALID != 0
            && time_range.duration.flags & (TIME_INDEFINITE | TIME_POSITIVE_INFINITY) != 0);
    if asset == 0 || !time_range.start.is_numeric() || !duration_allowed || !start_time.is_numeric() {
        make_error(error, "Invalid asset or time range for composition insertion");
        return false;
    }
    if time_range.duration.seconds() <= 0.0 {
        make_error(error, "Nothing to insert");
        return false;
    }
    note_primary_source_url(this, asset);
    let source_tracks = collections::array_items(runtime::send(asset, "tracks", &[]));
    let source_tracks = if source_tracks.is_empty() {
        asset_tracks(asset)
    } else {
        source_tracks
    };
    if source_tracks.is_empty() {
        return true;
    }
    for source_track in source_tracks {
        let media = string::get(runtime::send(source_track, "mediaType", &[]));
        let existing = compatible_track(this, 0, source_track);
        let target_track = if existing != 0 {
            existing
        } else {
            let created = add_track_to_composition(this, &media, 0, true);
            counted::release(created);
            created
        };
        if !insert_track_range(target_track, 0, time_range, source_track, start_time, error) {
            return false;
        }
    }
    true
}

extern "C" fn composition_insert_empty(this: Id, _: Sel, time_range: CmTimeRange) {
    let tracks = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        track_insert_empty(track, 0, time_range);
    }
}

extern "C" fn composition_remove_range(this: Id, _: Sel, time_range: CmTimeRange) {
    let tracks = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        track_remove_range(track, 0, time_range);
    }
}

extern "C" fn composition_scale_range(this: Id, _: Sel, time_range: CmTimeRange, duration: CmTime) {
    let tracks = ensure_composition(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        track_scale_range(track, 0, time_range, duration);
    }
}

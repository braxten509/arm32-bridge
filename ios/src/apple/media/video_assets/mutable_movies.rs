//! `AVMutableMovie` class registration, property setters, track editing, and timeline edits.
//!
//! Used by `super::movies` to register `AVMutableMovie` as a subclass of `AVMovie` with mutable
//! properties, track creation/removal, and time-range insertion, removal, and scaling.
//!
//! Uses `super::{movie_header, movie_tracks, movies, tracks}`, `crate::apple::core_data`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, mutable movie constructors, mutable property getters and
//! setters, track management handlers, and movie-wide timeline editing handlers.

use std::fs::File;
use std::sync::Mutex;

use super::movie_header::read_moov_from_bytes;
use super::movie_tracks;
use super::movies::{
    adopt_movie_state, ensure_movie, mark_movie_modified, set_error, url_file_path, MovieState,
    DEFAULT_MOVIE_TIMESCALE, MOVIES,
};
use super::tracks::{asset_tracks, track_of};
use super::{ERROR_FILE_FAILED_TO_PARSE, ERROR_UNKNOWN};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{Size, Transform};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE_WITH_VALUE: usize = 16;

/// Registers `AVMutableMovie` on top of `AVMovie`.
pub(super) fn register() {
    let mutable_movie = define_class("AVMutableMovie", "AVMovie", OBJECT_SIZE_WITH_VALUE);
    class_methods(
        mutable_movie,
        &[
            ("movieWithURL:options:error:", mutable_movie_with_url as usize),
            ("movieWithData:options:error:", mutable_movie_with_data as usize),
            (
                "movieWithSettingsFromMovie:options:error:",
                mutable_movie_from_movie as usize,
            ),
        ],
    );
    methods(
        mutable_movie,
        &[
            ("initWithURL:options:error:", mutable_movie_init_url as usize),
            ("initWithData:options:error:", mutable_movie_init_data as usize),
            (
                "initWithSettingsFromMovie:options:error:",
                mutable_movie_init_from_movie as usize,
            ),
            ("setDefaultMediaDataStorage:", movie_set_default_storage as usize),
            ("preferredRate", movie_preferred_rate as usize),
            ("setPreferredRate:", movie_set_preferred_rate as usize),
            ("preferredVolume", movie_preferred_volume as usize),
            ("setPreferredVolume:", movie_set_preferred_volume as usize),
            ("preferredTransform", movie_preferred_transform as usize),
            ("setPreferredTransform:", movie_set_preferred_transform as usize),
            ("timescale", movie_timescale as usize),
            ("setTimescale:", movie_set_timescale as usize),
            ("interleavingPeriod", movie_interleaving_period as usize),
            ("setInterleavingPeriod:", movie_set_interleaving_period as usize),
            ("isModified", movie_is_modified as usize),
            ("metadata", movie_metadata as usize),
            ("setMetadata:", movie_set_metadata as usize),
            (
                "addMutableTrackWithMediaType:copySettingsFromTrack:options:",
                movie_add_track as usize,
            ),
            (
                "addMutableTracksCopyingSettingsFromTracks:options:",
                movie_add_tracks_copying as usize,
            ),
            ("mutableTrackCompatibleWithTrack:", movie_compatible_track as usize),
            ("removeTrack:", movie_remove_track as usize),
            (
                "insertTimeRange:ofAsset:atTime:copySampleData:error:",
                movie_insert_asset as usize,
            ),
            ("insertEmptyTimeRange:", movie_insert_empty as usize),
            ("removeTimeRange:", movie_remove_range as usize),
            ("scaleTimeRange:toDuration:", movie_scale_range as usize),
        ],
    );
}

extern "C" fn mutable_movie_with_url(class: Class, _: Sel, url: Id, options: Id, error: *mut Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let initialized = mutable_movie_init_url(instance, 0, url, options, error);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn mutable_movie_with_data(class: Class, _: Sel, raw_data: Id, options: Id, error: *mut Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let initialized = mutable_movie_init_data(instance, 0, raw_data, options, error);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn mutable_movie_from_movie(class: Class, _: Sel, source: Id, options: Id, error: *mut Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let initialized = mutable_movie_init_from_movie(instance, 0, source, options, error);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn mutable_movie_init_url(this: Id, _: Sel, url: Id, _options: Id, error: *mut Id) -> Id {
    if url != 0 {
        let Some(path) = url_file_path(url) else {
            set_error(error, ERROR_FILE_FAILED_TO_PARSE, "Movie URL is not a file path");
            return 0;
        };
        if File::open(&path).is_err() {
            set_error(error, ERROR_FILE_FAILED_TO_PARSE, "Cannot open movie file");
            return 0;
        }
    }
    let _ = adopt_movie_state(this, url, 0, "AVMutableMovieTrack");
    this
}

extern "C" fn mutable_movie_init_data(this: Id, _: Sel, raw_data: Id, _options: Id, error: *mut Id) -> Id {
    if raw_data != 0 && (!data::is_data(raw_data) || read_moov_from_bytes(&data::bytes(raw_data)).is_none()) {
        set_error(error, ERROR_FILE_FAILED_TO_PARSE, "Movie data has no movie header");
        return 0;
    }
    let _ = adopt_movie_state(this, 0, raw_data, "AVMutableMovieTrack");
    this
}

extern "C" fn mutable_movie_init_from_movie(this: Id, _: Sel, source: Id, _options: Id, _error: *mut Id) -> Id {
    if source == 0 {
        let _ = adopt_movie_state(this, 0, 0, "AVMutableMovieTrack");
        return this;
    }
    let state = ensure_movie(source)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    MOVIES.adopt(
        this,
        Mutex::new(MovieState {
            url: 0,
            raw_data: 0,
            default_storage: counted::retain(state.default_storage),
            tracks: Vec::new(),
            timescale: state.timescale,
            preferred_rate: state.preferred_rate,
            preferred_volume: state.preferred_volume,
            preferred_transform: state.preferred_transform,
            interleaving_period: state.interleaving_period,
            modified: false,
            metadata: counted::retain(state.metadata),
            next_track_id: 1,
            can_contain_fragments: false,
            contains_fragments: false,
        }),
    );
    this
}

extern "C" fn movie_set_default_storage(this: Id, _: Sel, storage: Id) {
    let old = std::mem::replace(
        &mut ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .default_storage,
        counted::retain(storage),
    );
    counted::release(old);
}

extern "C" fn movie_preferred_rate(this: Id, _: Sel) -> f32 {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .preferred_rate
}

extern "C" fn movie_set_preferred_rate(this: Id, _: Sel, rate: f32) {
    let mut state = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.preferred_rate = rate;
    state.modified = true;
}

extern "C" fn movie_preferred_volume(this: Id, _: Sel) -> f32 {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .preferred_volume
}

extern "C" fn movie_set_preferred_volume(this: Id, _: Sel, volume: f32) {
    let mut state = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.preferred_volume = volume;
    state.modified = true;
}

extern "C" fn movie_preferred_transform(this: Id, _: Sel) -> Transform {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .preferred_transform
}

extern "C" fn movie_set_preferred_transform(this: Id, _: Sel, transform: Transform) {
    let mut state = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.preferred_transform = transform;
    state.modified = true;
}

extern "C" fn movie_timescale(this: Id, _: Sel) -> i32 {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .timescale
}

extern "C" fn movie_set_timescale(this: Id, _: Sel, scale: i32) {
    if scale > 0 {
        let mut state = ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.timescale = scale;
        state.modified = true;
    }
}

extern "C" fn movie_interleaving_period(this: Id, _: Sel) -> CmTime {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .interleaving_period
}

extern "C" fn movie_set_interleaving_period(this: Id, _: Sel, period: CmTime) {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .interleaving_period = period;
}

extern "C" fn movie_is_modified(this: Id, _: Sel) -> bool {
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .modified
}

extern "C" fn movie_metadata(this: Id, _: Sel) -> Id {
    let stored = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .metadata;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn movie_set_metadata(this: Id, _: Sel, metadata_array: Id) {
    let copied = if metadata_array != 0 {
        collections::array_from(&collections::array_items(metadata_array))
    } else {
        0
    };
    let old = {
        let mut state = ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.modified = true;
        std::mem::replace(&mut state.metadata, copied)
    };
    counted::release(old);
}

extern "C" fn movie_add_track(this: Id, _: Sel, media_type: Id, source_track: Id, _options: Id) -> Id {
    let media_text = string::get(media_type);
    let (track_id, storage) = {
        let mut state = ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let assigned = state.next_track_id;
        state.next_track_id += 1;
        state.modified = true;
        (assigned, state.default_storage)
    };
    let (natural_size, timescale) = if source_track != 0 {
        if let Some((_, info)) = track_of(source_track) {
            (
                Size {
                    width: info.width,
                    height: info.height,
                },
                info.timescale.max(1),
            )
        } else {
            let scale = runtime::send(source_track, "naturalTimeScale", &[]) as i32;
            (Size::default(), scale.max(DEFAULT_MOVIE_TIMESCALE))
        }
    } else {
        (Size::default(), DEFAULT_MOVIE_TIMESCALE)
    };
    let track = movie_tracks::make_mutable_track(this, track_id, &media_text, timescale, natural_size, storage);
    ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .push(counted::retain(track));
    counted::autorelease(track)
}

extern "C" fn movie_add_tracks_copying(this: Id, _: Sel, existing_tracks: Id, options: Id) -> Id {
    let mut created = Vec::new();
    for source in collections::array_items(existing_tracks) {
        let media = runtime::send(source, "mediaType", &[]);
        let track = movie_add_track(this, 0, media, source, options);
        if track != 0 {
            created.push(track);
        }
    }
    collections::array_autoreleased(&created)
}

extern "C" fn movie_compatible_track(this: Id, _: Sel, source_track: Id) -> Id {
    if source_track == 0 {
        return 0;
    }
    let wanted = string::get(runtime::send(source_track, "mediaType", &[]));
    let tracks = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    tracks
        .into_iter()
        .find(|&track| movie_tracks::track_media_of(track).as_deref() == Some(wanted.as_str()))
        .unwrap_or(0)
}

extern "C" fn movie_remove_track(this: Id, _: Sel, track: Id) {
    if track == 0 {
        return;
    }
    let removed = {
        let mut state = ensure_movie(this)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = state.tracks.len();
        state.tracks.retain(|&existing| existing != track);
        if state.tracks.len() < before {
            state.modified = true;
            true
        } else {
            false
        }
    };
    if removed {
        movie_tracks::detach_from_movie(track);
        counted::release(track);
    }
}

extern "C" fn movie_insert_asset(
    this: Id,
    _: Sel,
    time_range: CmTimeRange,
    asset: Id,
    start_time: CmTime,
    copy_sample_data: bool,
    error: *mut Id,
) -> bool {
    if asset == 0 || !time_range.start.is_numeric() || !time_range.duration.is_numeric() || !start_time.is_numeric() {
        set_error(error, ERROR_UNKNOWN, "Invalid asset or time range");
        return false;
    }
    let source_tracks = collections::array_items(runtime::send(asset, "tracks", &[]));
    let source_tracks = if source_tracks.is_empty() {
        asset_tracks(asset)
    } else {
        source_tracks
    };
    for source_track in source_tracks {
        let existing = movie_compatible_track(this, 0, source_track);
        let target = if existing != 0 {
            existing
        } else {
            let media = runtime::send(source_track, "mediaType", &[]);
            movie_add_track(this, 0, media, source_track, 0)
        };
        if !movie_tracks::insert_from_source(target, time_range, source_track, start_time, copy_sample_data, error) {
            return false;
        }
    }
    mark_movie_modified(this);
    true
}

extern "C" fn movie_insert_empty(this: Id, _: Sel, time_range: CmTimeRange) {
    let tracks = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        movie_tracks::apply_empty_range(track, time_range);
    }
}

extern "C" fn movie_remove_range(this: Id, _: Sel, time_range: CmTimeRange) {
    let tracks = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        movie_tracks::apply_remove_range(track, time_range);
    }
}

extern "C" fn movie_scale_range(this: Id, _: Sel, time_range: CmTimeRange, duration: CmTime) {
    let tracks = ensure_movie(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tracks
        .clone();
    for track in tracks {
        movie_tracks::apply_scale_range(track, time_range, duration);
    }
}

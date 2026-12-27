//! `AVFragmentedAsset`, `AVFragmentedMovie`, their track subclasses, and fragment minders.
//!
//! Used by `super::register` to inspect MP4/MOV movie fragments (`mvex`/`moof`/`traf`/`trun`) and
//! periodically poll growing files via `AVFragmentedAssetMinder` / `AVFragmentedMovieMinder`,
//! posting Apple's duration, fragments, and track-change notifications when new fragments arrive.
//!
//! Uses `super::{movie_header, movies, tracks}`, `crate::apple::core_data`,
//! `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: notification constants and minder state, `register`, fragmented asset and
//! movie handlers, and periodic minder polling logic.

use std::collections::HashMap;
use std::sync::Mutex;

use super::movie_header::{scan_fragments_path, FragmentScan};
use super::movies::{adopt_movie_state, MOVIES};
use super::tracks::{asset_path, asset_tracks, track_of};
use crate::apple::core_data::run_loop;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::media::core_video::{time_from_seconds, CmTime};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_MINDING_INTERVAL_SECONDS: f64 = 10.0;
const MINIMUM_POLL_INTERVAL_SECONDS: f64 = 0.05;
const OBJECT_SIZE_WITH_VALUE: usize = 16;

struct MinderEntry {
    asset: Id,
    last_scan: FragmentScan,
}

struct MinderState {
    interval: f64,
    entries: Vec<MinderEntry>,
    generation: u64,
}

impl Drop for MinderState {
    fn drop(&mut self) {
        let assets: Vec<Id> = self.entries.drain(..).map(|entry| entry.asset).collect();
        for asset in assets {
            decrement_minder_count(asset);
            counted::release(asset);
        }
    }
}

static MINDERS: Kind<Mutex<MinderState>> = Kind::new("AVFragmentedAssetMinder");
static MINDED_COUNTS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

/// Registers `AVFragmentedAsset`, `AVFragmentedAssetTrack`, `AVFragmentedAssetMinder`,
/// `AVFragmentedMovie`, `AVFragmentedMovieTrack`, and `AVFragmentedMovieMinder`.
pub(super) fn register() {
    let fragmented_asset = define_class("AVFragmentedAsset", "AVURLAsset", 8);
    class_methods(
        fragmented_asset,
        &[("fragmentedAssetWithURL:options:", fragmented_asset_make as usize)],
    );
    methods(
        fragmented_asset,
        &[
            ("isAssociatedWithFragmentMinder", is_associated_with_minder as usize),
            ("canContainFragments", fragmented_can_contain as usize),
            ("containsFragments", fragmented_contains as usize),
            ("duration", fragmented_duration as usize),
            ("tracks", fragmented_asset_tracks as usize),
            ("trackWithTrackID:", fragmented_track_with_id as usize),
            ("tracksWithMediaType:", fragmented_tracks_with_type as usize),
        ],
    );

    let _fragmented_track = define_class("AVFragmentedAssetTrack", "AVAssetTrack", 8);

    let fragmented_movie = define_class("AVFragmentedMovie", "AVMovie", OBJECT_SIZE_WITH_VALUE);
    class_methods(
        fragmented_movie,
        &[("movieWithURL:options:", fragmented_movie_make as usize)],
    );
    methods(
        fragmented_movie,
        &[
            ("initWithURL:options:", fragmented_movie_init as usize),
            ("isAssociatedWithFragmentMinder", is_associated_with_minder as usize),
            ("canContainMovieFragments", fragmented_can_contain as usize),
            ("containsMovieFragments", fragmented_contains as usize),
            ("canContainFragments", fragmented_can_contain as usize),
            ("containsFragments", fragmented_contains as usize),
            ("duration", fragmented_duration as usize),
        ],
    );

    let _fragmented_movie_track = define_class("AVFragmentedMovieTrack", "AVMovieTrack", OBJECT_SIZE_WITH_VALUE);

    MINDERS.define();
    let asset_minder = MINDERS.class();
    class_methods(
        asset_minder,
        &[(
            "fragmentedAssetMinderWithAsset:mindingInterval:",
            asset_minder_make as usize,
        )],
    );
    methods(
        asset_minder,
        &[
            ("initWithAsset:mindingInterval:", asset_minder_init as usize),
            ("mindingInterval", minder_interval as usize),
            ("setMindingInterval:", minder_set_interval as usize),
            ("assets", minder_assets as usize),
            ("addFragmentedAsset:", minder_add_asset as usize),
            ("removeFragmentedAsset:", minder_remove_asset as usize),
        ],
    );

    let movie_minder = define_class(
        "AVFragmentedMovieMinder",
        "AVFragmentedAssetMinder",
        OBJECT_SIZE_WITH_VALUE,
    );
    class_methods(
        movie_minder,
        &[(
            "fragmentedMovieMinderWithMovie:mindingInterval:",
            asset_minder_make as usize,
        )],
    );
    methods(
        movie_minder,
        &[
            ("initWithMovie:mindingInterval:", asset_minder_init as usize),
            ("movies", minder_assets as usize),
            ("addFragmentedMovie:", minder_add_asset as usize),
            ("removeFragmentedMovie:", minder_remove_asset as usize),
        ],
    );
}

fn increment_minder_count(asset: Id) {
    if asset == 0 {
        return;
    }
    let mut guard = MINDED_COUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get_or_insert_with(HashMap::new).entry(asset).or_insert(0);
    *entry += 1;
}

fn decrement_minder_count(asset: Id) {
    if asset == 0 {
        return;
    }
    let mut guard = MINDED_COUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(table) = guard.as_mut() {
        if let Some(count) = table.get_mut(&asset) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                table.remove(&asset);
            }
        }
    }
}

fn scan_for_asset(asset: Id) -> FragmentScan {
    asset_path(asset)
        .as_deref()
        .and_then(scan_fragments_path)
        .unwrap_or_default()
}

fn duration_from_scan(scan: &FragmentScan) -> Option<CmTime> {
    let mut best_seconds = if scan.movie_timescale > 0 && scan.moov_duration > 0 {
        scan.moov_duration as f64 / f64::from(scan.movie_timescale)
    } else {
        0.0
    };
    for &(_, timescale, base_duration, fragment_duration) in &scan.track_durations {
        let total = base_duration.saturating_add(fragment_duration);
        if timescale > 0 && total > 0 {
            let seconds = total as f64 / f64::from(timescale);
            if seconds > best_seconds {
                best_seconds = seconds;
            }
        }
    }
    (best_seconds > 0.0).then(|| time_from_seconds(best_seconds, scan.movie_timescale.max(1) as i32))
}

fn schedule_poll(minder: Id, generation: u64, delay: f64) {
    let clamped = if delay.is_finite() && delay > 0.0 {
        delay.max(MINIMUM_POLL_INTERVAL_SECONDS)
    } else {
        DEFAULT_MINDING_INTERVAL_SECONDS
    };
    run_loop::post_after(clamped, Box::new(move || poll_minder(minder, generation)));
}

fn poll_minder(minder: Id, generation: u64) {
    let Some(lock) = MINDERS.value(minder) else {
        return;
    };
    let (snapshot, next_interval) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.generation != generation || state.entries.is_empty() {
            return;
        }
        let items: Vec<(Id, FragmentScan)> = state
            .entries
            .iter()
            .map(|entry| (counted::retain(entry.asset), entry.last_scan.clone()))
            .collect();
        (items, state.interval)
    };

    let mut notifications: Vec<(&'static str, Id)> = Vec::new();
    let mut updated_scans: Vec<(Id, FragmentScan)> = Vec::new();

    for (asset, previous) in snapshot {
        let current = scan_for_asset(asset);
        let is_movie = runtime::is_kind_of(asset, runtime::class_named("AVFragmentedMovie"));
        if current != previous {
            let had_fragments = previous.fragment_count > 0;
            let has_fragments = current.fragment_count > 0;
            if had_fragments != has_fragments {
                notifications.push((
                    if is_movie {
                        "AVFragmentedMovieContainsMovieFragmentsDidChangeNotification"
                    } else {
                        "AVAssetContainsFragmentsDidChangeNotification"
                    },
                    asset,
                ));
            }
            if had_fragments && !has_fragments {
                notifications.push((
                    if is_movie {
                        "AVFragmentedMovieWasDefragmentedNotification"
                    } else {
                        "AVAssetWasDefragmentedNotification"
                    },
                    asset,
                ));
            }
            if current.track_durations != previous.track_durations || current.moov_duration != previous.moov_duration {
                notifications.push((
                    if is_movie {
                        "AVFragmentedMovieDurationDidChangeNotification"
                    } else {
                        "AVAssetDurationDidChangeNotification"
                    },
                    asset,
                ));
                notifications.push((
                    if is_movie {
                        "AVFragmentedMovieTrackTimeRangeDidChangeNotification"
                    } else {
                        "AVAssetTrackTimeRangeDidChangeNotification"
                    },
                    asset,
                ));
                notifications.push((
                    if is_movie {
                        "AVFragmentedMovieTrackSegmentsDidChangeNotification"
                    } else {
                        "AVAssetTrackSegmentsDidChangeNotification"
                    },
                    asset,
                ));
            }
            if let Some(movie_lock) = MOVIES.value(asset) {
                let mut movie_state = movie_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                movie_state.can_contain_fragments = current.can_contain_fragments;
                movie_state.contains_fragments = has_fragments;
            }
            updated_scans.push((asset, current));
        } else {
            counted::release(asset);
        }
    }

    if let Some(lock) = MINDERS.value(minder) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (asset, new_scan) in &updated_scans {
            if let Some(entry) = state.entries.iter_mut().find(|entry| entry.asset == *asset) {
                entry.last_scan = new_scan.clone();
            }
        }
    }

    for (name, asset) in notifications {
        foundation::post(name, asset, 0);
    }
    for (asset, _) in updated_scans {
        counted::release(asset);
    }

    schedule_poll(minder, generation, next_interval);
}

extern "C" fn fragmented_asset_make(class: Class, _: Sel, url: Id, options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_held(instance, "url", url);
    let _ = options;
    counted::autorelease(instance)
}

extern "C" fn fragmented_movie_make(class: Class, _: Sel, url: Id, options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(fragmented_movie_init(instance, 0, url, options))
}

extern "C" fn fragmented_movie_init(this: Id, _: Sel, url: Id, _options: Id) -> Id {
    let _ = adopt_movie_state(this, url, 0, "AVFragmentedMovieTrack");
    this
}

extern "C" fn is_associated_with_minder(this: Id, _: Sel) -> bool {
    MINDED_COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.get(&this).copied().unwrap_or(0) > 0)
}

extern "C" fn fragmented_can_contain(this: Id, _: Sel) -> bool {
    scan_for_asset(this).can_contain_fragments
}

extern "C" fn fragmented_contains(this: Id, _: Sel) -> bool {
    scan_for_asset(this).fragment_count > 0
}

extern "C" fn fragmented_duration(this: Id, _: Sel) -> CmTime {
    let scan = scan_for_asset(this);
    if let Some(duration) = duration_from_scan(&scan) {
        return duration;
    }
    let tracks = asset_tracks(this);
    let longest = tracks
        .into_iter()
        .filter_map(track_of)
        .map(|(_, info)| info)
        .max_by(|first, second| {
            let left = if first.timescale > 0 {
                first.duration as f64 / f64::from(first.timescale)
            } else {
                0.0
            };
            let right = if second.timescale > 0 {
                second.duration as f64 / f64::from(second.timescale)
            } else {
                0.0
            };
            left.total_cmp(&right)
        });
    match longest {
        Some(info) if info.timescale > 0 => CmTime::new(info.duration, info.timescale),
        _ => CmTime::new(0, 1),
    }
}

extern "C" fn fragmented_asset_tracks(this: Id, _: Sel) -> Id {
    let base_tracks = asset_tracks(this);
    let fragmented_class = runtime::class_named("AVFragmentedAssetTrack");
    for &track in &base_tracks {
        if !runtime::is_kind_of(track, fragmented_class) {
            unsafe { *(track as *mut Class) = fragmented_class };
        }
    }
    if let Some(list) = property_get(this, "tracks") {
        list as Id
    } else {
        collections::array_autoreleased(&base_tracks)
    }
}

extern "C" fn fragmented_track_with_id(this: Id, _: Sel, wanted_id: i32) -> Id {
    let list = collections::array_items(fragmented_asset_tracks(this, 0));
    list.into_iter()
        .find(|&track| track_of(track).is_some_and(|(_, info)| info.id == wanted_id))
        .unwrap_or(0)
}

extern "C" fn fragmented_tracks_with_type(this: Id, _: Sel, media: Id) -> Id {
    let wanted = string::get(media);
    let list: Vec<Id> = collections::array_items(fragmented_asset_tracks(this, 0))
        .into_iter()
        .filter(|&track| track_of(track).is_some_and(|(_, info)| info.media == wanted))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn asset_minder_make(class: Class, _: Sel, asset: Id, interval: f64) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(asset_minder_init(instance, 0, asset, interval))
}

extern "C" fn asset_minder_init(this: Id, _: Sel, asset: Id, interval: f64) -> Id {
    let effective_interval = if interval.is_finite() && interval > 0.0 {
        interval
    } else {
        DEFAULT_MINDING_INTERVAL_SECONDS
    };
    MINDERS.adopt(
        this,
        Mutex::new(MinderState {
            interval: effective_interval,
            entries: Vec::new(),
            generation: 1,
        }),
    );
    if asset != 0 {
        minder_add_asset(this, 0, asset);
    }
    this
}

extern "C" fn minder_interval(this: Id, _: Sel) -> f64 {
    MINDERS.value(this).map_or(DEFAULT_MINDING_INTERVAL_SECONDS, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).interval
    })
}

extern "C" fn minder_set_interval(this: Id, _: Sel, interval: f64) {
    if !interval.is_finite() || interval <= 0.0 {
        return;
    }
    let Some(lock) = MINDERS.value(this) else {
        return;
    };
    let (generation, has_entries) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.interval = interval;
        state.generation = state.generation.wrapping_add(1);
        (state.generation, !state.entries.is_empty())
    };
    if has_entries {
        schedule_poll(this, generation, interval);
    }
}

extern "C" fn minder_assets(this: Id, _: Sel) -> Id {
    let Some(lock) = MINDERS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let list: Vec<Id> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entries
        .iter()
        .map(|entry| entry.asset)
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn minder_add_asset(this: Id, _: Sel, asset: Id) {
    if asset == 0 {
        return;
    }
    let Some(lock) = MINDERS.value(this) else {
        return;
    };
    let scan = scan_for_asset(asset);
    let schedule = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.entries.iter().any(|entry| entry.asset == asset) {
            return;
        }
        let was_empty = state.entries.is_empty();
        state.entries.push(MinderEntry {
            asset: counted::retain(asset),
            last_scan: scan,
        });
        increment_minder_count(asset);
        was_empty.then_some((state.generation, state.interval))
    };
    property_set(asset, "fragmentMinderCount", 1);
    if let Some((generation, interval)) = schedule {
        schedule_poll(this, generation, interval);
    }
}

extern "C" fn minder_remove_asset(this: Id, _: Sel, asset: Id) {
    if asset == 0 {
        return;
    }
    let Some(lock) = MINDERS.value(this) else {
        return;
    };
    let removed = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = state.entries.len();
        state.entries.retain(|entry| entry.asset != asset);
        if state.entries.len() < before {
            if state.entries.is_empty() {
                state.generation = state.generation.wrapping_add(1);
            }
            true
        } else {
            false
        }
    };
    if removed {
        decrement_minder_count(asset);
        counted::release(asset);
    }
}

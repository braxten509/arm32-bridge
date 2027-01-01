//! Whether a video is ready, where it is, and seeking in it.
//!
//! Used by `super::video_player`, `super::video_output` and the Android app (`video_clock`,
//! `video_prepared`, `video_seek_finished`). Uses `video_assets` to look at the file.
//!
//! Main parts, in order: the clock and open seeks, `probe_item` and the status, times, `seek`, headless
//! playback, and the current time and seek messages of items and players.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::{player_item, showing, watching, CmTime, VIDEO_SCREEN};
use crate::apple::core_data::run_loop;
use crate::apple::media::{core_video, video_assets};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::{
    counted,
    properties::{property_get, property_set, property_set_held},
};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

pub(super) const READY: isize = 1;
const FAILED: isize = 2;
const MEDIA_TIMESCALE: i32 = 1_000_000;
static NEXT_SEEK: AtomicU64 = AtomicU64::new(1);
static SEEKS: Mutex<Option<HashMap<Id, Seek>>> = Mutex::new(None);
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Clock {
    token: u64,
    micros: i64,
    host: u64,
    rate: f64,
}

struct Seek {
    number: u64,
    time: CmTime,
    block: usize,
}

fn seeks() -> MutexGuard<'static, Option<HashMap<Id, Seek>>> {
    SEEKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn probe_item(item: Id, asset: Id) {
    // A remote video is loaded and judged by its own loader thread.
    if super::super::streaming::probe(item, asset) {
        return;
    }
    counted::retain(item);
    counted::retain(asset);
    let work = move || {
        let result: Option<Option<String>> = if video_assets::is_composition(asset) {
            Some(
                video_assets::composition_validate_sources(asset)
                    .err()
                    .map(str::to_string),
            )
        } else {
            video_assets::asset_path(asset).and_then(|path| match video_assets::file_tracks(&path) {
                Ok(tracks) if !tracks.is_empty() => Some(None),
                Err(error) if VIDEO_SCREEN.get().is_none() || std::fs::File::open(&path).is_err() => Some(Some(error)),
                _ => None,
            })
        };
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if item_status(item, 0) == 0 {
                if let Some(result) = result {
                    set_status(item, result.as_deref());
                }
            }
            counted::release(item);
            counted::release(asset);
        })));
    };
    if !video_assets::is_ready(asset) {
        video_assets::gather_then(asset, work);
    } else if std::thread::Builder::new()
        .name("ios-media-probe".into())
        .spawn(work)
        .is_err()
    {
        counted::release(item);
        counted::release(asset);
    }
}

pub(in crate::apple::media::media) fn set_status(item: Id, failure: Option<&str>) {
    if item == 0 {
        return;
    }
    let old = item_status(item, 0);
    let status = if failure.is_some() { FAILED } else { READY };
    if old == status {
        return;
    }
    if let Some(error) = failure {
        let created = extras::error_autoreleased("AVFoundationErrorDomain", -11800, error);
        property_set_held(item, "loadError", created);
        super::super::metrics_events::publish_error(item, created);
    } else {
        property_set_held(item, "loadError", 0);
        super::super::metrics_events::publish_ready(item);
    }
    property_set(item, "loadStatus", status as u64);
    watching::tell_status(item, old);
    audio_mix_set(item);
}

/// The item has another audio mix, or is ready to play now: with both, what listens in gets prepared.
pub(in crate::apple::media) fn audio_mix_set(item: Id) {
    if item_status(item, 0) == READY {
        super::super::tap_preparing::prepare_ready_item(item);
    }
}

pub(super) extern "C" fn item_status(item: Id, _: Sel) -> isize {
    property_get(item, "loadStatus").unwrap_or(0) as isize
}

pub(super) extern "C" fn item_error(item: Id, _: Sel) -> Id {
    property_get(item, "loadError").unwrap_or(0) as Id
}

fn remember_time(item: Id, time: CmTime) {
    let micros = (super::cm_time_get_seconds(time) * 1e6) as u64;
    moved_to(item, micros);
    property_set(item, "positionMicros", micros);
    property_set(item, "clockHostNanos", mach::now_nanos());
}

/// The property of an item that keeps where its end was last told.
pub(super) const END_TOLD: &str = "endToldMicros";
/// Going back this far before the end lets it be told again.
const PLAYED_AGAIN_MICROS: u64 = 250_000;

/// Forgets a told end once the clock is well before it again.
fn moved_to(item: Id, micros: u64) {
    if property_get(item, END_TOLD).is_some_and(|told| micros + PLAYED_AGAIN_MICROS < told) {
        property_set(item, END_TOLD, 0);
    }
}

/// Hands a video displaced from the single native `VideoScreen` over to its own headless clock.
///
/// Snapshots its media time from the screen clock, completes any pending seek onto the headless
/// timeline, and schedules end-of-playback delivery if it was actively playing.
pub(super) fn handoff_from_screen(token: u64, player: Id, item: Id, paused: bool) {
    let now = mach::now_nanos();
    let clock = *CLOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let micros = match clock {
        Some(clock) if clock.token == token => {
            let elapsed = (now as i128 - clock.host as i128) as f64 * 0.001;
            (clock.micros as f64 + elapsed * clock.rate).max(0.0) as u64
        }
        _ => property_get(item, "positionMicros").unwrap_or(0),
    };
    let is_movie_player = property_get(player, "moviePlayer").is_some();
    let movie_playing = property_get(player, "playbackState") == Some(1);
    let rate = if paused {
        0.0
    } else if is_movie_player {
        if movie_playing {
            1.0
        } else {
            0.0
        }
    } else {
        f64::from(super::player_rate(player, 0))
    };
    property_set(item, "positionMicros", micros);
    property_set(item, "clockHostNanos", now);
    property_set(item, "clockRate", rate.to_bits());

    let pending = seeks().as_mut().and_then(|table| table.remove(&item));
    if let Some(seek) = pending {
        remember_time(item, seek.time);
        let target_seconds = super::cm_time_get_seconds(seek.time).max(0.0);
        super::super::audio_mix_player::seek_for_item(item, target_seconds);
        super::super::composition_layer::did_seek(item);
        super::super::legible_output::item_did_seek(item);
        super::super::metrics_events::publish_seek(
            item,
            true,
            core_video::CmTime::new(seek.time.value, seek.time.timescale),
        );
        complete(seek, true);
    }

    if !paused && rate != 0.0 {
        if is_movie_player {
            schedule_displaced_movie_end(player);
        } else {
            schedule_headless_end(player, item, rate as f32);
        }
    }
}

/// Schedules a displaced `MPMoviePlayerController`'s end after its remaining duration without
/// stealing the screen back on repeat.
pub(in crate::apple::media::media) fn schedule_displaced_movie_end(player: Id) {
    let duration = super::super::movie_player::movie_duration_seconds(player);
    let remaining = if duration.is_finite() && duration > 0.0 {
        let now = super::cm_time_get_seconds(time_at(player, mach::now_nanos()));
        (duration - now).max(0.0)
    } else {
        0.0
    };
    let generation = super::bump_skip_generation(player);
    let playback_number = super::playback_generation(player);
    run_loop::post_after(
        remaining,
        Box::new(move || {
            if property_get(player, "skipGeneration").unwrap_or(0) == generation
                && super::playback_generation(player) == playback_number
                && property_get(player, "playbackState") == Some(1)
            {
                super::super::movie_player::movie_player_ended(player, false, true);
            }
        }),
    );
}

/// Puts the item's clock at `seconds`, running at `rate` from now on.
pub(in crate::apple::media::media) fn set_clock(item: Id, seconds: f64, rate: f64) {
    if item == 0 {
        return;
    }
    let micros = (seconds.max(0.0) * 1e6) as u64;
    moved_to(item, micros);
    property_set(item, "positionMicros", micros);
    property_set(item, "clockHostNanos", mach::now_nanos());
    property_set(item, "clockRate", rate.to_bits());
}

/// Records the current playback speed on `item` and updates its position anchor.
pub(super) fn note_rate(item: Id, rate: f64) {
    if item == 0 {
        return;
    }
    let now = mach::now_nanos();
    let current = time_at(item, now);
    property_set(item, "positionMicros", current.value.max(0) as u64);
    property_set(item, "clockHostNanos", now);
    property_set(item, "clockRate", rate.to_bits());
}

pub(super) fn time_at(item: Id, host: u64) -> CmTime {
    let token = showing()
        .filter(|current| current.item == item)
        .map(|current| current.token);
    let clock = *CLOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let micros = match clock {
        Some(clock) if token == Some(clock.token) => {
            let elapsed = (host as i128 - clock.host as i128) as f64 * 0.001;
            (clock.micros as f64 + elapsed * clock.rate).max(0.0) as i64
        }
        _ => {
            let base = property_get(item, "positionMicros").unwrap_or(0) as i64;
            let rate = property_get(item, "clockRate").map(f64::from_bits).unwrap_or(0.0);
            let anchor = property_get(item, "clockHostNanos").unwrap_or(host);
            if rate != 0.0 {
                let elapsed = (host as i128 - anchor as i128) as f64 * 0.001;
                (base as f64 + elapsed * rate).max(0.0) as i64
            } else {
                base
            }
        }
    };
    CmTime::valid(micros, MEDIA_TIMESCALE)
}

/// Where `item` is now, in seconds.
pub(in crate::apple::media::media) fn seconds_now(item: Id) -> f64 {
    super::cm_time_get_seconds(time_at(item, mach::now_nanos()))
}

pub(in crate::apple::media::media) fn item_time_at_host(item: Id, host: u64) -> core_video::CmTime {
    let time = time_at(item, host);
    core_video::CmTime::new(time.value, time.timescale)
}

pub fn video_clock(token: u64, micros: i64, host: u64, rate: f64) {
    let active = showing();
    if active.is_some_and(|current| current.token == token) {
        *CLOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Clock {
            token,
            micros,
            host,
            rate,
        });
        if let Some(current) = *active {
            property_set(current.item, "positionMicros", micros.max(0) as u64);
            super::super::audio_mix_player::sync_clock_for_item(current.item, micros.max(0) as f64 * 1e-6, rate);
        }
    }
}

pub fn video_prepared(token: u64) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let current = *showing();
        if let Some(current) = current.filter(|current| current.token == token) {
            set_status(current.item, None);
        }
    })));
}

fn complete(seek: Seek, finished: bool) {
    if seek.block == 0 {
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let block = seek.block as *mut BlockHeader;
        let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*block).invoke) };
        invoke(seek.block, u8::from(finished));
        mach::block_release(block);
    })));
}

pub(super) extern "C" fn cancel_seek(item: Id, _: Sel) {
    let old = seeks().as_mut().and_then(|table| table.remove(&item));
    if let Some(old) = old {
        complete(old, false);
    }
}

pub(super) fn seek(item: Id, time: CmTime, completion: usize) {
    if item != 0 {
        // A film from a server that failed: a playlist never answers, a file says it is done.
        if let Some(answers) = super::super::streaming::seek_after_failure(item) {
            if answers {
                let block = mach::block_copy(completion as *mut BlockHeader) as usize;
                complete(Seek { number: 0, time, block }, true);
            }
            return;
        }
        let duration = super::cm_time_get_seconds(time);
        if duration.is_finite() && duration >= 0.0 && item_status(item, 0) != FAILED {
            super::super::metrics_events::publish_seek(
                item,
                false,
                core_video::CmTime::new(time.value, time.timescale),
            );
            let seek = Seek {
                number: NEXT_SEEK.fetch_add(1, Ordering::Relaxed),
                time,
                block: mach::block_copy(completion as *mut BlockHeader) as usize,
            };
            let number = seek.number;
            let active = *showing();
            let old = seeks().get_or_insert_with(HashMap::new).insert(item, seek);
            if let Some(old) = old {
                complete(old, false);
            }
            if super::super::streaming::is_streaming(item) {
                // Done once the picture there has come from the server, or it has failed.
                remember_time(item, time);
                let finished = Box::new(move |reached| finish(item, number, reached));
                super::super::streaming::seek_then(item, duration, finished);
                return;
            }
            if let (Some(current), Some(screen)) = (active.filter(|current| current.item == item), VIDEO_SCREEN.get()) {
                if !(screen.seek)(current.token, number, (duration * 1000.0).round() as i64) {
                    finish(item, number, false);
                }
            } else {
                remember_time(item, time);
                reschedule_headless_end_for_item(item);
                run_loop::post(run_loop::Work::Native(Box::new(move || finish(item, number, true))));
            }
            return;
        }
    }
    complete(
        Seek {
            number: 0,
            time,
            block: mach::block_copy(completion as *mut BlockHeader) as usize,
        },
        false,
    );
}

pub fn video_seek_finished(token: u64, number: u64, finished: bool) {
    let current = *showing();
    if let Some(current) = current.filter(|current| current.token == token) {
        finish(current.item, number, finished);
    } else if !finished {
        let item = seeks().as_ref().and_then(|table| {
            table
                .iter()
                .find(|(_, seek)| seek.number == number)
                .map(|(&item, _)| item)
        });
        if let Some(item) = item {
            finish(item, number, false);
        }
    }
}

fn finish(item: Id, number: u64, finished: bool) {
    let seek = {
        let mut guard = seeks();
        guard.as_mut().and_then(|table| {
            if table.get(&item).is_some_and(|seek| seek.number == number) {
                table.remove(&item)
            } else {
                None
            }
        })
    };
    if let Some(seek) = seek {
        // A film from a server keeps its own clock.
        if finished && VIDEO_SCREEN.get().is_none() && !super::super::streaming::is_streaming(item) {
            remember_time(item, seek.time);
        }
        if finished {
            let target_seconds = super::cm_time_get_seconds(seek.time).max(0.0);
            super::super::audio_mix_player::seek_for_item(item, target_seconds);
            super::super::composition_layer::did_seek(item);
            super::super::legible_output::item_did_seek(item);
        }
        super::super::metrics_events::publish_seek(
            item,
            true,
            core_video::CmTime::new(seek.time.value, seek.time.timescale),
        );
        complete(seek, finished);
    }
}

/// Registers `AVPlayerItem` and `AVPlayer` seek selectors backed by `seek`.
pub(super) fn register_seek_methods(item: Class, player: Class) {
    methods(
        item,
        &[
            ("seekToTime:", item_seek_to_time as usize),
            ("seekToTime:completionHandler:", item_seek_to_time_completion as usize),
            (
                "seekToTime:toleranceBefore:toleranceAfter:",
                item_seek_to_time_tolerance as usize,
            ),
            (
                "seekToTime:toleranceBefore:toleranceAfter:completionHandler:",
                item_seek_to_time_tolerance_completion as usize,
            ),
            ("seekToDate:", item_seek_to_date as usize),
            ("seekToDate:completionHandler:", item_seek_to_date_completion as usize),
            ("cancelPendingSeeks", cancel_seek as usize),
        ],
    );
    methods(
        player,
        &[
            ("seekToTime:", player_seek_to_time as usize),
            ("seekToTime:completionHandler:", player_seek_to_time_completion as usize),
            (
                "seekToTime:toleranceBefore:toleranceAfter:",
                player_seek_to_time_tolerance as usize,
            ),
            (
                "seekToTime:toleranceBefore:toleranceAfter:completionHandler:",
                player_seek_to_time_tolerance_completion as usize,
            ),
        ],
    );
}

extern "C" fn item_seek_to_time(this: Id, _selector: Sel, time: CmTime) {
    seek(this, time, 0);
}

extern "C" fn item_seek_to_time_completion(this: Id, _selector: Sel, time: CmTime, completion: usize) {
    seek(this, time, completion);
}

extern "C" fn item_seek_to_time_tolerance(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
) {
    seek(this, time, 0);
}

extern "C" fn item_seek_to_time_tolerance_completion(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
    completion: usize,
) {
    seek(this, time, completion);
}

extern "C" fn item_seek_to_date(_this: Id, _selector: Sel, _date: Id) -> bool {
    false
}

extern "C" fn item_seek_to_date_completion(_this: Id, _selector: Sel, _date: Id, completion: usize) -> bool {
    seek(0, CmTime::valid(0, 1), completion);
    false
}

extern "C" fn player_seek_to_time(this: Id, _selector: Sel, time: CmTime) {
    seek(property_get(this, "item").unwrap_or(0) as Id, time, 0);
}

extern "C" fn player_seek_to_time_completion(this: Id, _selector: Sel, time: CmTime, completion: usize) {
    seek(property_get(this, "item").unwrap_or(0) as Id, time, completion);
}

extern "C" fn player_seek_to_time_tolerance(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
) {
    seek(property_get(this, "item").unwrap_or(0) as Id, time, 0);
}

extern "C" fn player_seek_to_time_tolerance_completion(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
    completion: usize,
) {
    seek(property_get(this, "item").unwrap_or(0) as Id, time, completion);
}

/// How long `item` is, in seconds; not a number while nobody knows.
pub(in crate::apple::media::media) fn duration_of(item: Id) -> f64 {
    if item == 0 {
        return f64::NAN;
    }
    let selector = runtime::sel("duration");
    let Some(implementation) = runtime::imp_for(item, selector) else {
        return f64::NAN;
    };
    let duration: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
    super::cm_time_get_seconds(duration(item, selector))
}

/// Reschedules headless end timers for any playing player holding `item` off-screen after a seek.
fn reschedule_headless_end_for_item(item: Id) {
    let active_player = showing().map(|current| current.player);
    for player in watching::players_of(item) {
        if active_player == Some(player) || super::player_item(player, 0) != item {
            continue;
        }
        let rate = super::player_rate(player, 0);
        if rate != 0.0 && !watching::is_waiting(player) && item_status(item, 0) == READY {
            schedule_headless_end(player, item, rate);
        }
    }
}

/// Schedules headless playback completion after the item's remaining duration at `rate`.
fn schedule_headless_end(player: Id, item: Id, rate: f32) {
    if property_get(player, "moviePlayer").is_some() {
        return super::super::movie_player::movie_player_ended(player, false, false);
    }
    if rate > 0.0 && super::super::sound_only::plays(player, item) {
        return super::super::sound_only::watch(player);
    }
    let end_seconds = super::transitions::effective_end_seconds(item);
    if !end_seconds.is_finite() || end_seconds <= 0.0 || !rate.is_finite() || rate == 0.0 {
        return super::tell_ended(player, item);
    }
    let now = super::cm_time_get_seconds(time_at(item, mach::now_nanos()));
    let remaining = if rate > 0.0 {
        (end_seconds - now).max(0.0) / f64::from(rate)
    } else {
        now.max(0.0) / f64::from(-rate)
    };
    let generation = super::bump_skip_generation(item);
    run_loop::post_after(
        remaining,
        Box::new(move || {
            if property_get(item, "skipGeneration").unwrap_or(0) == generation && super::player_item(player, 0) == item
            {
                super::end(player, item, true);
            }
        }),
    );
}

/// Starts headless playback on `player` once `item` finishes loading as ready.
pub(super) fn resume_when_ready(player: Id, item: Id) {
    let on_screen = VIDEO_SCREEN.get().is_some() && !super::super::sound_only::plays(player, item);
    if on_screen || super::player_item(player, 0) != item {
        return;
    }
    let rate = super::player_rate(player, 0);
    if rate == 0.0 {
        return;
    }
    watching::clear_waiting(player);
    note_rate(item, f64::from(rate));
    watching::settle(player);
    schedule_headless_end(player, item, rate);
}

/// Advances playback by its own clock: no native video screen is attached, or there is only sound.
pub(super) fn show_headless_video(player: Id, item: Id, path: &str, desired: f32) {
    if property_get(player, "moviePlayer").is_some() {
        let failed = match video_assets::file_tracks(path) {
            Ok(tracks) if !tracks.is_empty() => {
                set_status(item, None);
                false
            }
            _ => {
                set_status(item, Some("The media format could not be read"));
                true
            }
        };
        super::super::movie_player::movie_player_ended(player, failed, false);
        return;
    }
    let status = item_status(item, 0);
    if status == 0 {
        watching::begin_waiting(player);
        return;
    }
    if status != READY {
        watching::clear_waiting(player);
        watching::settle(player);
        super::super::queue_player::skip_failed(player, item, super::playback_generation(player));
        return;
    }
    if watching::waits_to_minimize_stalling(player) {
        watching::begin_waiting(player);
        let generation = super::bump_skip_generation(item);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if property_get(item, "skipGeneration").unwrap_or(0) == generation
                && super::player_item(player, 0) == item
                && super::player_rate(player, 0) != 0.0
            {
                let rate = super::player_rate(player, 0);
                watching::clear_waiting(player);
                note_rate(item, f64::from(rate));
                watching::settle(player);
                schedule_headless_end(player, item, rate);
            }
        })));
    } else {
        watching::clear_waiting(player);
        note_rate(item, f64::from(desired));
        watching::settle(player);
        schedule_headless_end(player, item, desired);
    }
}

// ----- The current time -----

pub(super) extern "C" fn item_current_time(this: Id, _selector: Sel) -> CmTime {
    time_at(this, mach::now_nanos())
}

pub(super) extern "C" fn player_current_time(this: Id, selector: Sel) -> CmTime {
    item_current_time(player_item(this, selector), selector)
}

/// Settles any pending seek for `item` once with `finished = false` (used on activity rebuild).
pub(super) fn settle_pending_seek(item: Id) {
    let pending = seeks()
        .as_ref()
        .and_then(|table| table.get(&item).map(|seek| seek.number));
    if let Some(number) = pending {
        finish(item, number, false);
    }
}

//! `MPMoviePlayerController` stand-in backed by the shared phone video screen.
//!
//! Used by `super::register`, `super::video_player` (when a movie ends), and `super::media_tests`.
//! Uses `super::video_player`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::fw::{collections, foundation, geometry, runloop,
//! string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: playback-state constants, `register`, `movie_player_ended`, test helper
//! for synchronous notifications, and private `MPMoviePlayerController` methods.

use super::video_player::{close_video_of, make_callback, pause_video_of, show_video};
use crate::apple::core_data::collections;
use crate::apple::core_data::foundation;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::{ignore_double, ignore_integer, ignore_object, return_true};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const MOVIE_STOPPED: u64 = 0;
const MOVIE_PLAYING: u64 = 1;
const MOVIE_PAUSED: u64 = 2;
/// `MPMovieRepeatModeOne`.
const REPEAT_MODE_ONE: u64 = 1;
/// `MPMovieLoadStatePlayable | MPMovieLoadStatePlaythroughOK`.
const LOAD_STATE_READY: isize = 3;

#[cfg(test)]
thread_local! {
    /// Delivers movie notifications immediately in unit tests without pumping other tests' work.
    static NOTICES_AT_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Registers `MPMoviePlayerController` and the exported MediaPlayer notification constants.
pub(super) fn register(registry: &mut Registry) {
    let movie = define_class("MPMoviePlayerController", "NSObject", 8);
    methods(
        movie,
        &[
            ("initWithContentURL:", movie_init_with_url as usize),
            ("contentURL", movie_url as usize),
            ("setContentURL:", movie_set_url as usize),
            ("play", movie_play as usize),
            ("prepareToPlay", movie_prepare as usize),
            ("isPreparedToPlay", return_true as usize),
            ("pause", movie_pause as usize),
            ("stop", movie_stop as usize),
            ("view", movie_view as usize),
            ("backgroundView", movie_background_view as usize),
            ("playbackState", movie_playback_state as usize),
            ("loadState", movie_load_state as usize),
            ("duration", movie_zero_seconds as usize),
            ("playableDuration", movie_zero_seconds as usize),
            ("currentPlaybackTime", movie_zero_seconds as usize),
            ("setCurrentPlaybackTime:", ignore_double as usize),
            ("setInitialPlaybackTime:", ignore_double as usize),
            ("setEndPlaybackTime:", ignore_double as usize),
            ("repeatMode", movie_repeat_mode as usize),
            ("setRepeatMode:", movie_set_repeat_mode as usize),
            ("shouldAutoplay", movie_should_autoplay as usize),
            ("setShouldAutoplay:", movie_set_should_autoplay as usize),
            ("setControlStyle:", ignore_integer as usize),
            ("setScalingMode:", ignore_integer as usize),
            ("setMovieSourceType:", ignore_integer as usize),
            ("setMovieControlMode:", ignore_integer as usize),
            ("setUseApplicationAudioSession:", ignore_integer as usize),
            ("setFullscreen:", ignore_integer as usize),
            ("setFullscreen:animated:", movie_ignore_two_booleans as usize),
            ("setBackgroundColor:", ignore_object as usize),
        ],
    );

    // The movie player's notification names and keys are their own text.
    for name in [
        "MPMovieDurationAvailableNotification",
        "MPMoviePlayerContentPreloadDidFinishNotification",
        "MPMoviePlayerLoadStateDidChangeNotification",
        "MPMoviePlayerPlaybackDidFinishNotification",
        "MPMoviePlayerPlaybackDidFinishReasonUserInfoKey",
        "MPMoviePlayerPlaybackStateDidChangeNotification",
        "MPMoviePlayerNowPlayingMovieDidChangeNotification",
        "MPMoviePlayerWillEnterFullscreenNotification",
        "MPMoviePlayerDidExitFullscreenNotification",
        "MPMediaLibraryDidChangeNotification",
        "MPMusicPlayerControllerNowPlayingItemDidChangeNotification",
        "MPMusicPlayerControllerPlaybackStateDidChangeNotification",
    ] {
        registry.data(name, leak(string::make(name)));
    }
    registry.data("MPMediaItemPropertyPersistentID", leak(string::make("persistentID")));
}

/// Restarts a repeating movie or posts `MPMoviePlayerPlaybackDidFinishNotification` on end.
pub(super) fn movie_player_ended(player: Id) {
    struct Ended(Id);
    let ended = Box::into_raw(Box::new(Ended(player))) as usize;
    let block = make_callback(ended, |data| {
        let player = unsafe { Box::from_raw(data as *mut Ended) }.0;
        if property_get(player, "playbackState") != Some(MOVIE_PLAYING) {
            return;
        }
        if property_get(player, "repeatMode") == Some(REPEAT_MODE_ONE) {
            return show_video(player, player, &movie_path(player));
        }
        set_movie_state(player, MOVIE_STOPPED);
        let info = collections::dictionary_from(&[(
            string::make("MPMoviePlayerPlaybackDidFinishReasonUserInfoKey"),
            collections::number_int(0),
        )]);
        foundation::post("MPMoviePlayerPlaybackDidFinishNotification", player, info);
    });
    run_loop::post(run_loop::Work::Block(block));
}

#[cfg(test)]
pub(super) fn set_notices_at_once(immediate: bool) {
    NOTICES_AT_ONCE.with(|cell| cell.set(immediate));
}

/// Posts a movie player notification on a later turn, matching MediaPlayer.
fn movie_notice_later(player: Id, name: &'static str) {
    #[cfg(test)]
    if NOTICES_AT_ONCE.with(|cell| cell.get()) {
        return foundation::post(name, player, 0);
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        foundation::post(name, player, 0)
    })));
}

/// Announces load state, duration, and preload notifications once per loaded movie.
fn movie_loaded(player: Id) {
    if property_get(player, "loadTold").unwrap_or(0) != 0 {
        return;
    }
    property_set(player, "loadTold", 1);
    for name in [
        "MPMoviePlayerLoadStateDidChangeNotification",
        "MPMovieDurationAvailableNotification",
        "MPMoviePlayerContentPreloadDidFinishNotification",
    ] {
        movie_notice_later(player, name);
    }
}

/// Updates playback state and posts a state-change notification when it actually changed.
fn set_movie_state(player: Id, state: u64) {
    let old = property_get(player, "playbackState").unwrap_or(MOVIE_STOPPED);
    property_set(player, "playbackState", state);
    if old != state {
        movie_notice_later(player, "MPMoviePlayerPlaybackStateDidChangeNotification");
    }
}

fn movie_path(player: Id) -> String {
    let url = movie_url(player, 0);
    if url == 0 {
        String::new()
    } else {
        string::get(runtime::send(url, "path", &[]))
    }
}

extern "C" fn movie_init_with_url(this: Id, _selector: Sel, url: Id) -> Id {
    property_set(this, "moviePlayer", 1);
    property_set(this, "url", url as u64);
    this
}

extern "C" fn movie_url(this: Id, _selector: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

/// Stops any active movie, resets load state, and autoplays the new URL when previously playing.
extern "C" fn movie_set_url(this: Id, _selector: Sel, url: Id) {
    let was_playing = property_get(this, "playbackState") == Some(MOVIE_PLAYING);
    if property_get(this, "playbackState").unwrap_or(MOVIE_STOPPED) != MOVIE_STOPPED {
        movie_stop(this, 0);
    }
    property_set(this, "url", url as u64);
    property_set(this, "loadTold", 0);
    if was_playing && property_get(this, "shouldAutoplay").unwrap_or(1) != 0 {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if property_get(this, "playbackState").unwrap_or(MOVIE_STOPPED) == MOVIE_STOPPED {
                movie_play(this, 0);
            }
        })));
    }
}

extern "C" fn movie_play(this: Id, _selector: Sel) {
    property_set(this, "moviePlayer", 1);
    movie_loaded(this);
    set_movie_state(this, MOVIE_PLAYING);
    show_video(this, this, &movie_path(this));
}

extern "C" fn movie_prepare(this: Id, _selector: Sel) {
    // shouldAutoplay (YES unless the game says no) starts it once ready.
    if property_get(this, "shouldAutoplay").unwrap_or(1) != 0
        && property_get(this, "playbackState").unwrap_or(MOVIE_STOPPED) == MOVIE_STOPPED
    {
        return movie_play(this, 0);
    }
    movie_loaded(this);
}

extern "C" fn movie_pause(this: Id, _selector: Sel) {
    set_movie_state(this, MOVIE_PAUSED);
    pause_video_of(this);
}

extern "C" fn movie_stop(this: Id, _selector: Sel) {
    set_movie_state(this, MOVIE_STOPPED);
    property_set(this, "rate", 0);
    close_video_of(this);
}

/// Returns or lazily allocates a full-screen `UIView` linked back to this movie player.
fn movie_view_named(this: Id, key: &'static str) -> Id {
    if let Some(view) = property_get(this, key) {
        return view as Id;
    }
    let screen = runtime::send(runtime::class_named("UIScreen") as Id, "mainScreen", &[]);
    let bounds: Rect = unsafe {
        let selector = runtime::sel("bounds");
        let implementation = runtime::imp_for(screen, selector).unwrap();
        let method: extern "C" fn(Id, Sel) -> Rect = std::mem::transmute(implementation);
        method(screen, selector)
    };
    let view = runtime::send(runtime::class_named("UIView") as Id, "alloc", &[]);
    let view = unsafe {
        let selector = runtime::sel("initWithFrame:");
        let implementation = runtime::imp_for(view, selector).unwrap();
        let method: extern "C" fn(Id, Sel, Rect) -> Id = std::mem::transmute(implementation);
        method(view, selector, bounds)
    };
    property_set(view, "moviePlayerOf", this as u64);
    property_set(this, key, view as u64);
    view
}

extern "C" fn movie_view(this: Id, _selector: Sel) -> Id {
    movie_view_named(this, "view")
}

extern "C" fn movie_background_view(this: Id, _selector: Sel) -> Id {
    movie_view_named(this, "backgroundView")
}

extern "C" fn movie_playback_state(this: Id, _selector: Sel) -> isize {
    property_get(this, "playbackState").unwrap_or(MOVIE_STOPPED) as isize
}

extern "C" fn movie_load_state(_this: Id, _selector: Sel) -> isize {
    LOAD_STATE_READY
}

extern "C" fn movie_zero_seconds(_this: Id, _selector: Sel) -> f64 {
    0.0
}

extern "C" fn movie_set_repeat_mode(this: Id, _selector: Sel, mode: isize) {
    property_set(this, "repeatMode", mode as u64);
}

extern "C" fn movie_repeat_mode(this: Id, _selector: Sel) -> isize {
    property_get(this, "repeatMode").unwrap_or(0) as isize
}

extern "C" fn movie_set_should_autoplay(this: Id, _selector: Sel, autoplay: u8) {
    property_set(this, "shouldAutoplay", (autoplay != 0) as u64);
}

extern "C" fn movie_should_autoplay(this: Id, _selector: Sel) -> bool {
    property_get(this, "shouldAutoplay").unwrap_or(1) != 0
}

extern "C" fn movie_ignore_two_booleans(_this: Id, _selector: Sel, _fullscreen: u8, _animated: u8) {}

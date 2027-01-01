//! `MPMoviePlayerController` and `MPMoviePlayerViewController` stand-ins backed by the video screen.
//!
//! Used by `super::register`, `super::video_player` (when a movie ends), and `super::media_tests`.
//! Uses `super::video_player`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::apple::{core_data, graphics}`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: playback-state constants, `register`, `movie_player_ended`, test helper
//! for synchronous notifications, `MPMoviePlayerController` methods, and
//! `MPMoviePlayerViewController` plus `UIViewController` presentation category methods.

use super::video_player::{
    close_video_of, make_callback, pause_video_of, playback_generation, schedule_displaced_movie_end, set_clock,
    show_video,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::foundation;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::media::video_assets;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple::shared::stubs::{ignore_double, return_true};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const MOVIE_STOPPED: u64 = 0;
const MOVIE_PLAYING: u64 = 1;
const MOVIE_PAUSED: u64 = 2;
/// `MPMovieRepeatModeOne`.
const REPEAT_MODE_ONE: u64 = 1;
/// `MPMovieFinishReasonPlaybackEnded`.
const FINISH_REASON_ENDED: i64 = 0;
/// `MPMovieFinishReasonPlaybackError`.
const FINISH_REASON_ERROR: i64 = 1;
/// `MPMovieLoadStatePlayable | MPMovieLoadStatePlaythroughOK`.
const LOAD_STATE_READY: isize = 3;
/// `MPMovieControlStyleDefault` (embedded controls).
const CONTROL_STYLE_DEFAULT: u64 = 1;
/// `MPMovieControlStyleFullscreen` (default inside `MPMoviePlayerViewController`).
const CONTROL_STYLE_FULLSCREEN: u64 = 2;
/// `MPMovieScalingModeAspectFit`.
const SCALING_MODE_ASPECT_FIT: u64 = 1;

#[cfg(feature = "own_tests")]
thread_local! {
    /// Delivers movie notifications immediately in unit tests without pumping other tests' work.
    static NOTICES_AT_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Registers `MPMoviePlayerController`, `MPMoviePlayerViewController`, `UIViewController` movie
/// presentation helpers, and exported MediaPlayer notification constants.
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
            ("setInitialPlaybackTime:", movie_set_initial_time as usize),
            ("setEndPlaybackTime:", movie_set_end_time as usize),
            ("repeatMode", movie_repeat_mode as usize),
            ("setRepeatMode:", movie_set_repeat_mode as usize),
            ("shouldAutoplay", movie_should_autoplay as usize),
            ("setShouldAutoplay:", movie_set_should_autoplay as usize),
            ("controlStyle", movie_control_style as usize),
            ("setControlStyle:", movie_set_control_style as usize),
            ("scalingMode", movie_scaling_mode as usize),
            ("setScalingMode:", movie_set_scaling_mode as usize),
            ("movieSourceType", movie_source_type as usize),
            ("setMovieSourceType:", movie_set_source_type as usize),
            ("setMovieControlMode:", movie_set_control_mode as usize),
            ("setUseApplicationAudioSession:", movie_set_use_app_session as usize),
            ("isFullscreen", movie_is_fullscreen as usize),
            ("setFullscreen:", movie_set_fullscreen as usize),
            ("setFullscreen:animated:", movie_set_fullscreen_animated as usize),
            ("setBackgroundColor:", movie_set_background_color as usize),
        ],
    );

    let movie_controller = define_class("MPMoviePlayerViewController", "UIViewController", 8);
    methods(
        movie_controller,
        &[
            ("init", movie_controller_init as usize),
            ("initWithContentURL:", movie_controller_init_with_url as usize),
            ("moviePlayer", movie_controller_player as usize),
            ("view", movie_controller_view as usize),
            ("loadView", movie_controller_load_view as usize),
            ("viewDidAppear:", movie_controller_did_appear as usize),
            ("shouldAutorotateToInterfaceOrientation:", return_true as usize),
        ],
    );
    let view_controller = runtime::class_named("UIViewController");
    if view_controller != 0 {
        methods(
            view_controller,
            &[
                (
                    "presentMoviePlayerViewControllerAnimated:",
                    view_controller_present_movie as usize,
                ),
                (
                    "dismissMoviePlayerViewControllerAnimated",
                    view_controller_dismiss_movie as usize,
                ),
            ],
        );
    }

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

extern "C" fn movie_set_initial_time(this: Id, _: Sel, value: f64) {
    property_set(this, "initialPlaybackTime", value.to_bits());
}

extern "C" fn movie_set_end_time(this: Id, _: Sel, value: f64) {
    property_set(this, "endPlaybackTime", value.to_bits());
}

extern "C" fn movie_set_control_mode(this: Id, _: Sel, mode: isize) {
    property_set(this, "movieControlMode", mode as u64);
}

extern "C" fn movie_set_use_app_session(this: Id, _: Sel, enabled: u8) {
    property_set(this, "useApplicationAudioSession", u64::from(enabled != 0));
}

extern "C" fn movie_set_background_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "backgroundColor", color);
}

/// Returns the media duration in seconds for `player`'s movie URL, cached per URL.
pub(super) fn movie_duration_seconds(player: Id) -> f64 {
    if let Some(bits) = property_get(player, "movieDurationBits") {
        let cached = f64::from_bits(bits);
        if cached.is_finite() && cached >= 0.0 {
            return cached;
        }
    }
    let path = movie_path(player);
    let duration = video_assets::file_tracks(&path)
        .ok()
        .map(|tracks| {
            tracks
                .into_iter()
                .filter(|track| track.timescale > 0)
                .map(|track| track.duration as f64 / track.timescale as f64)
                .fold(0.0f64, f64::max)
        })
        .unwrap_or(0.0);
    property_set(player, "movieDurationBits", duration.to_bits());
    duration
}

/// Restarts a repeating movie on normal end, or posts `MPMoviePlayerPlaybackDidFinishNotification`.
///
/// A failed playback never repeats and reports `MPMovieFinishReasonPlaybackError`. When displaced
/// off-screen, a repeating movie continues looping on its headless clock without stealing the screen.
pub(super) fn movie_player_ended(player: Id, failed: bool, displaced_offscreen: bool) {
    let playback_number = playback_generation(player);
    struct Ended(Id, bool, bool, u64);
    let ended = Box::into_raw(Box::new(Ended(player, failed, displaced_offscreen, playback_number))) as usize;
    let block = make_callback(ended, |data| {
        let Ended(player, failed, displaced_offscreen, expected_playback) =
            *unsafe { Box::from_raw(data as *mut Ended) };
        if playback_generation(player) != expected_playback
            || property_get(player, "playbackState") != Some(MOVIE_PLAYING)
        {
            return;
        }
        if !failed && property_get(player, "repeatMode") == Some(REPEAT_MODE_ONE) {
            if displaced_offscreen {
                set_clock(player, 0.0, 1.0);
                schedule_displaced_movie_end(player);
                return;
            }
            return show_video(player, player, &movie_path(player));
        }
        set_movie_state(player, MOVIE_STOPPED);
        let reason = if failed {
            FINISH_REASON_ERROR
        } else {
            FINISH_REASON_ENDED
        };
        let mut entries = vec![(
            string::hand_out("MPMoviePlayerPlaybackDidFinishReasonUserInfoKey"),
            collections::number_int(reason),
        )];
        if failed {
            let error = property_get(player, "loadError").unwrap_or(0) as Id;
            if error != 0 {
                entries.push((string::hand_out("error"), error));
            }
        }
        let info = collections::dictionary_from(&entries);
        foundation::post("MPMoviePlayerPlaybackDidFinishNotification", player, info);
    });
    run_loop::post(run_loop::Work::Block(block));
}

#[cfg(feature = "own_tests")]
pub(super) fn set_notices_at_once(immediate: bool) {
    NOTICES_AT_ONCE.with(|cell| cell.set(immediate));
}

/// Posts a movie player notification on a later turn, matching MediaPlayer.
fn movie_notice_later(player: Id, name: &'static str) {
    #[cfg(feature = "own_tests")]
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
    property_set_held(this, "url", url);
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
    property_set_held(this, "url", url);
    property_set(this, "loadTold", 0);
    property_set(this, "movieDurationBits", f64::NAN.to_bits());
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

extern "C" fn movie_control_style(this: Id, _selector: Sel) -> isize {
    property_get(this, "controlStyle").unwrap_or(CONTROL_STYLE_DEFAULT) as isize
}

extern "C" fn movie_set_control_style(this: Id, _selector: Sel, style: isize) {
    property_set(this, "controlStyle", style as u64);
}

extern "C" fn movie_scaling_mode(this: Id, _selector: Sel) -> isize {
    property_get(this, "scalingMode").unwrap_or(SCALING_MODE_ASPECT_FIT) as isize
}

extern "C" fn movie_set_scaling_mode(this: Id, _selector: Sel, mode: isize) {
    property_set(this, "scalingMode", mode as u64);
}

extern "C" fn movie_source_type(this: Id, _selector: Sel) -> isize {
    property_get(this, "movieSourceType").unwrap_or(0) as isize
}

extern "C" fn movie_set_source_type(this: Id, _selector: Sel, source_type: isize) {
    property_set(this, "movieSourceType", source_type as u64);
}

extern "C" fn movie_is_fullscreen(this: Id, _selector: Sel) -> bool {
    property_get(this, "fullscreen").unwrap_or(0) != 0
}

extern "C" fn movie_set_fullscreen(this: Id, _selector: Sel, fullscreen: u8) {
    property_set(this, "fullscreen", (fullscreen != 0) as u64);
}

extern "C" fn movie_set_fullscreen_animated(this: Id, _selector: Sel, fullscreen: u8, _animated: u8) {
    property_set(this, "fullscreen", (fullscreen != 0) as u64);
}

/// Allocates and configures the owned `MPMoviePlayerController` for a movie view controller.
fn attach_movie_player(controller: Id, url: Id) -> Id {
    let allocated = runtime::send(runtime::class_named("MPMoviePlayerController") as Id, "alloc", &[]);
    let player = runtime::send(allocated, "initWithContentURL:", &[url]);
    property_set(player, "controlStyle", CONTROL_STYLE_FULLSCREEN);
    property_set(controller, "moviePlayer", player as u64);
    let view = runtime::send(player, "view", &[]);
    property_set(controller, "view", view as u64);
    player
}

/// Starts autoplay once per movie controller when presented or shown while stopped.
fn autoplay_movie_controller(controller: Id) {
    if controller == 0
        || property_get(controller, "autoplayed").unwrap_or(0) != 0
        || !runtime::responds(controller, "moviePlayer")
    {
        return;
    }
    let player = runtime::send(controller, "moviePlayer", &[]);
    if player != 0
        && property_get(player, "shouldAutoplay").unwrap_or(1) != 0
        && property_get(player, "playbackState").unwrap_or(MOVIE_STOPPED) == MOVIE_STOPPED
    {
        property_set(controller, "autoplayed", 1);
        runtime::send(player, "prepareToPlay", &[]);
    }
}

extern "C" fn movie_controller_init(this: Id, _selector: Sel) -> Id {
    movie_controller_init_with_url(this, 0, 0)
}

extern "C" fn movie_controller_init_with_url(this: Id, _selector: Sel, url: Id) -> Id {
    attach_movie_player(this, url);
    this
}

extern "C" fn movie_controller_player(this: Id, _selector: Sel) -> Id {
    if let Some(player) = property_get(this, "moviePlayer") {
        if player != 0 {
            return player as Id;
        }
    }
    attach_movie_player(this, 0)
}

extern "C" fn movie_controller_load_view(this: Id, _selector: Sel) {
    let player = movie_controller_player(this, 0);
    let view = runtime::send(player, "view", &[]);
    property_set(this, "view", view as u64);
}

extern "C" fn movie_controller_view(this: Id, _selector: Sel) -> Id {
    let player = movie_controller_player(this, 0);
    let view = runtime::send(player, "view", &[]);
    property_set(this, "view", view as u64);
    view
}

extern "C" fn movie_controller_did_appear(this: Id, _selector: Sel, _animated: u8) {
    autoplay_movie_controller(this);
}

extern "C" fn view_controller_present_movie(this: Id, _selector: Sel, movie_controller: Id) {
    if movie_controller == 0 {
        return;
    }
    // Present without slide delay so an immediately ended/skipped movie can dismiss cleanly.
    runtime::send(
        this,
        "presentViewController:animated:completion:",
        &[movie_controller, 0, 0],
    );
    autoplay_movie_controller(movie_controller);
}

extern "C" fn view_controller_dismiss_movie(this: Id, _selector: Sel) {
    let presented = runtime::send(this, "presentedViewController", &[]);
    let target = if presented != 0 { presented } else { this };
    if runtime::responds(target, "moviePlayer") {
        let player = runtime::send(target, "moviePlayer", &[]);
        if player != 0 && property_get(player, "playbackState").unwrap_or(MOVIE_STOPPED) != MOVIE_STOPPED {
            runtime::send(player, "stop", &[]);
        }
    }
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[0, 0]);
}

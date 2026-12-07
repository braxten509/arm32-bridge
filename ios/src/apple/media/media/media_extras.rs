//! Additional iOS 6.1 methods for `AVAudioSession`, `AVPlayer`, and `MPMoviePlayerController`.
//!
//! Registered by `super::register` right after the base session, video player, and movie player
//! classes so existing playback hooks are preserved via `add_missing_methods`.
//!
//! Uses `super::video_player::CmTime`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry::Size`, `crate::apple::screens::controls::call_block_later`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: default audio/video constants, time-observer storage, `register`,
//! missing-selector installers, `AVAudioSession` extras, `AVPlayer` extras, and
//! `MPMoviePlayerController` extras.

use std::collections::HashMap;
use std::sync::Mutex;

use super::video_player::CmTime;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls::call_block_later;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const DEFAULT_SAMPLE_RATE_HZ: f64 = 44_100.0;
const DEFAULT_IO_BUFFER_SECONDS: f64 = 0.0116;
const DEFAULT_OUTPUT_CHANNELS: isize = 2;
/// `MPMovieMediaTypeMaskVideo | MPMovieMediaTypeMaskAudio`.
const DEFAULT_MOVIE_MEDIA_TYPES: usize = 3;
const UNKNOWN_PLAYBACK_TIME: f64 = -1.0;

static TIME_OBSERVERS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

/// Registers missing iOS 6.1 selectors on `AVAudioSession`, `AVPlayer`, and `MPMoviePlayerController`.
pub(super) fn register() {
    register_route_classes();
    register_audio_session_extras();
    register_av_player_extras();
    register_movie_player_extras();
}

fn add_missing_methods(class: Class, list: &[(&str, usize)]) {
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| {
            let selector = runtime::sel(name);
            runtime::lock().lookup(class, selector).is_none()
        })
        .collect();
    if !missing.is_empty() {
        methods(class, &missing);
    }
}

fn add_missing_class_methods(class: Class, list: &[(&str, usize)]) {
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| !runtime::responds(class, name))
        .collect();
    if !missing.is_empty() {
        class_methods(class, &missing);
    }
}

fn register_route_classes() {
    let port = define_class("AVAudioSessionPortDescription", "NSObject", 8);
    add_missing_methods(
        port,
        &[
            ("portType", port_speaker_name as usize),
            ("portName", port_speaker_name as usize),
            ("UID", port_speaker_name as usize),
            ("channels", empty_array as usize),
        ],
    );
    let route = define_class("AVAudioSessionRouteDescription", "NSObject", 8);
    add_missing_methods(
        route,
        &[("inputs", empty_array as usize), ("outputs", route_outputs as usize)],
    );
}

fn register_audio_session_extras() {
    let session = runtime::class_named("AVAudioSession");
    if session == 0 {
        return;
    }
    add_missing_methods(
        session,
        &[
            ("categoryOptions", session_category_options as usize),
            ("currentHardwareInputNumberOfChannels", zero_integer as usize),
            (
                "currentHardwareOutputNumberOfChannels",
                session_output_channels as usize,
            ),
            ("currentRoute", session_current_route as usize),
            ("inputDataSource", stubs::return_nil as usize),
            ("inputDataSources", empty_array as usize),
            ("inputGain", zero_float as usize),
            ("inputIsAvailable", stubs::return_false as usize),
            ("isInputAvailable", stubs::return_false as usize),
            ("isInputGainSettable", stubs::return_false as usize),
            ("inputLatency", zero_double as usize),
            ("outputLatency", session_io_buffer_duration as usize),
            ("inputNumberOfChannels", zero_integer as usize),
            ("mode", session_mode as usize),
            ("outputDataSource", stubs::return_nil as usize),
            ("outputDataSources", empty_array as usize),
            ("overrideOutputAudioPort:error:", session_override_port as usize),
            ("preferredHardwareSampleRate", session_sample_rate as usize),
            ("preferredIOBufferDuration", session_io_buffer_duration as usize),
            ("setActive:withFlags:error:", session_set_active_flags as usize),
            ("setInputDataSource:error:", session_accept_object_error as usize),
            ("setInputGain:error:", session_reject_gain_error as usize),
            ("setOutputDataSource:error:", session_accept_object_error as usize),
        ],
    );
}

fn register_av_player_extras() {
    let observer = define_class("_GBAVPlayerTimeObserver", "NSObject", 8);
    counted::count_class(observer);
    let player = runtime::class_named("AVPlayer");
    if player == 0 {
        return;
    }
    add_missing_class_methods(player, &[("playerWithURL:", player_with_url as usize)]);
    add_missing_methods(
        player,
        &[
            ("initWithURL:", player_init_with_url as usize),
            ("actionAtItemEnd", player_action_at_end as usize),
            (
                "addBoundaryTimeObserverForTimes:queue:usingBlock:",
                player_add_boundary_observer as usize,
            ),
            (
                "addPeriodicTimeObserverForInterval:queue:usingBlock:",
                player_add_periodic_observer as usize,
            ),
            ("removeTimeObserver:", player_remove_observer as usize),
            ("allowsAirPlayVideo", player_allows_airplay as usize),
            ("setAllowsAirPlayVideo:", player_set_allows_airplay as usize),
            ("allowsExternalPlayback", player_allows_external as usize),
            ("setAllowsExternalPlayback:", player_set_allows_external as usize),
            ("isAirPlayVideoActive", stubs::return_false as usize),
            ("isExternalPlaybackActive", stubs::return_false as usize),
            ("isClosedCaptionDisplayEnabled", player_closed_captions as usize),
            ("setClosedCaptionDisplayEnabled:", player_set_closed_captions as usize),
            ("externalPlaybackVideoGravity", player_external_gravity as usize),
            ("setExternalPlaybackVideoGravity:", player_set_external_gravity as usize),
            (
                "usesAirPlayVideoWhileAirPlayScreenIsActive",
                player_uses_airplay_screen as usize,
            ),
            (
                "setUsesAirPlayVideoWhileAirPlayScreenIsActive:",
                player_set_uses_airplay_screen as usize,
            ),
            (
                "usesExternalPlaybackWhileExternalScreenIsActive",
                player_uses_external_screen as usize,
            ),
            (
                "setUsesExternalPlaybackWhileExternalScreenIsActive:",
                player_set_uses_external_screen as usize,
            ),
            (
                "outputObscuredDueToInsufficientExternalProtection",
                stubs::return_false as usize,
            ),
            ("error", stubs::return_nil as usize),
            ("masterClock", player_master_clock as usize),
            ("setMasterClock:", player_set_master_clock as usize),
            ("prerollAtRate:completionHandler:", player_preroll as usize),
            ("cancelPendingPrerolls", stubs::return_nothing as usize),
            ("seekToDate:", player_seek_to_date as usize),
            ("seekToDate:completionHandler:", player_seek_to_date_completion as usize),
            ("setRate:time:atHostTime:", player_set_rate_at_time as usize),
        ],
    );
}

fn register_movie_player_extras() {
    let movie = runtime::class_named("MPMoviePlayerController");
    if movie == 0 {
        return;
    }
    add_missing_methods(
        movie,
        &[
            ("accessLog", stubs::return_nil as usize),
            ("errorLog", stubs::return_nil as usize),
            ("allowsAirPlay", movie_allows_airplay as usize),
            ("setAllowsAirPlay:", movie_set_allows_airplay as usize),
            ("isAirPlayVideoActive", stubs::return_false as usize),
            ("backgroundColor", movie_background_color as usize),
            ("initialPlaybackTime", movie_initial_time as usize),
            ("endPlaybackTime", movie_end_time as usize),
            ("movieControlMode", movie_control_mode as usize),
            ("movieMediaTypes", movie_media_types as usize),
            ("naturalSize", movie_natural_size as usize),
            ("readyForDisplay", stubs::return_true as usize),
            ("useApplicationAudioSession", movie_use_app_session as usize),
            ("timedMetadata", stubs::return_nil as usize),
            ("thumbnailImageAtTime:timeOption:", movie_thumbnail_at_time as usize),
            (
                "requestThumbnailImagesAtTimes:timeOption:",
                movie_request_thumbnails as usize,
            ),
            ("cancelAllThumbnailImageRequests", stubs::return_nothing as usize),
        ],
    );
}

define_property!(
    player_allows_airplay,
    player_set_allows_airplay,
    "allowsAirPlay",
    bool,
    true
);
define_property!(
    player_allows_external,
    player_set_allows_external,
    "allowsExternalPlayback",
    bool,
    true
);
define_property!(
    player_closed_captions,
    player_set_closed_captions,
    "closedCaptions",
    bool,
    false
);
define_property!(
    player_uses_airplay_screen,
    player_set_uses_airplay_screen,
    "usesAirPlayScreen",
    bool,
    false
);
define_property!(
    player_uses_external_screen,
    player_set_uses_external_screen,
    "usesExternalScreen",
    bool,
    false
);
define_property!(player_master_clock, player_set_master_clock, "masterClock", assign, 0);
define_property!(
    movie_allows_airplay,
    movie_set_allows_airplay,
    "allowsAirPlay",
    bool,
    false
);

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn zero_integer(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn zero_float(_: Id, _: Sel) -> f32 {
    0.0
}

extern "C" fn zero_double(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn empty_array(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn port_speaker_name(_: Id, _: Sel) -> Id {
    string::make("Speaker")
}

extern "C" fn route_outputs(_: Id, _: Sel) -> Id {
    let port = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "AVAudioSessionPortDescription",
    )));
    collections::array_autoreleased(&[port])
}

extern "C" fn session_category_options(this: Id, _: Sel) -> usize {
    property_get(this, "categoryOptions").unwrap_or(0) as usize
}

extern "C" fn session_output_channels(_: Id, _: Sel) -> isize {
    DEFAULT_OUTPUT_CHANNELS
}

extern "C" fn session_current_route(_: Id, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "AVAudioSessionRouteDescription",
    )))
}

extern "C" fn session_mode(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "mode").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("AVAudioSessionModeDefault")
    }
}

extern "C" fn session_sample_rate(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredSampleRate")
        .map(f64::from_bits)
        .filter(|rate| *rate > 0.0)
        .unwrap_or(DEFAULT_SAMPLE_RATE_HZ)
}

extern "C" fn session_io_buffer_duration(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredIOBufferDuration")
        .map(f64::from_bits)
        .filter(|duration| *duration > 0.0)
        .unwrap_or(DEFAULT_IO_BUFFER_SECONDS)
}

extern "C" fn session_override_port(this: Id, _: Sel, port: usize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "overridePort", port as u64);
    true
}

extern "C" fn session_set_active_flags(_: Id, _: Sel, _active: bool, _flags: isize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn session_accept_object_error(_: Id, _: Sel, _value: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn session_reject_gain_error(_: Id, _: Sel, _gain: f32, error_out: *mut Id) -> bool {
    clear_error(error_out);
    false
}

extern "C" fn player_with_url(class: Class, _: Sel, url: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(allocated, "initWithURL:", &[url]);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn player_init_with_url(this: Id, _: Sel, url: Id) -> Id {
    let item = runtime::send(runtime::class_named("AVPlayerItem"), "playerItemWithURL:", &[url]);
    runtime::send(this, "initWithPlayerItem:", &[item])
}

extern "C" fn player_action_at_end(this: Id, _: Sel) -> isize {
    property_get(this, "actionAtItemEnd").unwrap_or(0) as isize
}

fn release_observer_token(token: Id) {
    let removed = TIME_OBSERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&token));
    if let Some(copied) = removed {
        if copied != 0 {
            block_release(copied as *mut BlockHeader);
        }
    }
}

fn record_time_observer(block: usize) -> Id {
    let token = runtime::alloc_instance(runtime::class_named("_GBAVPlayerTimeObserver"));
    counted::track(token, release_observer_token);
    let copied = if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    };
    let replaced = TIME_OBSERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(token, copied);
    if let Some(old) = replaced {
        if old != 0 {
            block_release(old as *mut BlockHeader);
        }
    }
    counted::autorelease(token)
}

extern "C" fn player_add_periodic_observer(_: Id, _: Sel, _interval: CmTime, _queue: usize, block: usize) -> Id {
    record_time_observer(block)
}

extern "C" fn player_add_boundary_observer(_: Id, _: Sel, _times: Id, _queue: usize, block: usize) -> Id {
    record_time_observer(block)
}

extern "C" fn player_remove_observer(_: Id, _: Sel, token: Id) {
    if token != 0 {
        release_observer_token(token);
    }
}

extern "C" fn player_external_gravity(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "externalVideoGravity").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("AVLayerVideoGravityResizeAspect")
    }
}

extern "C" fn player_set_external_gravity(this: Id, _: Sel, gravity: Id) {
    property_set_object(this, "externalVideoGravity", gravity);
}

extern "C" fn player_preroll(_: Id, _: Sel, _rate: f32, completion: usize) {
    call_block_later(completion, [1, 0, 0]);
}

extern "C" fn player_seek_to_date(this: Id, _: Sel, date: Id) {
    let item = runtime::send(this, "currentItem", &[]);
    if item != 0 && runtime::responds(item, "seekToDate:") {
        runtime::send(item, "seekToDate:", &[date]);
    }
}

extern "C" fn player_seek_to_date_completion(this: Id, _: Sel, date: Id, completion: usize) {
    let item = runtime::send(this, "currentItem", &[]);
    if item != 0 && runtime::responds(item, "seekToDate:completionHandler:") {
        runtime::send(item, "seekToDate:completionHandler:", &[date, completion]);
    } else {
        call_block_later(completion, [1, 0, 0]);
    }
}

extern "C" fn player_set_rate_at_time(this: Id, _: Sel, rate: f32, _item_time: CmTime, _host_time: CmTime) {
    let selector = runtime::sel("setRate:");
    if let Some(implementation) = runtime::imp_for(this, selector) {
        let setter: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(implementation) };
        setter(this, selector, rate);
    }
}

extern "C" fn movie_background_color(this: Id, _: Sel) -> Id {
    property_get(this, "backgroundColor").unwrap_or(0) as Id
}

extern "C" fn movie_initial_time(this: Id, _: Sel) -> f64 {
    property_get(this, "initialPlaybackTime")
        .map(f64::from_bits)
        .unwrap_or(UNKNOWN_PLAYBACK_TIME)
}

extern "C" fn movie_end_time(this: Id, _: Sel) -> f64 {
    property_get(this, "endPlaybackTime")
        .map(f64::from_bits)
        .unwrap_or(UNKNOWN_PLAYBACK_TIME)
}

extern "C" fn movie_control_mode(this: Id, _: Sel) -> isize {
    property_get(this, "movieControlMode").unwrap_or(0) as isize
}

extern "C" fn movie_media_types(_: Id, _: Sel) -> usize {
    DEFAULT_MOVIE_MEDIA_TYPES
}

extern "C" fn movie_natural_size(_: Id, _: Sel) -> Size {
    Size {
        width: 0.0,
        height: 0.0,
    }
}

extern "C" fn movie_use_app_session(this: Id, _: Sel) -> bool {
    property_get(this, "useApplicationAudioSession").unwrap_or(1) != 0
}

extern "C" fn movie_thumbnail_at_time(_: Id, _: Sel, _time: f64, _option: isize) -> Id {
    0
}

extern "C" fn movie_request_thumbnails(_: Id, _: Sel, _times: Id, _option: isize) {}

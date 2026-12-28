//! Unit tests for Phase 7 `AVFoundation` extras and `MediaPlayer` music library stand-ins.
//!
//! Run by Cargo tests as a companion module of `crate::apple::media::media`. Verifies missing
//! iOS 6.1 selectors on `AVAudioSession`, `AVAudioPlayer`, `AVPlayer`, and
//! `MPMoviePlayerController`, plus `MPMusicPlayerController`, `MPMediaQuery`, `MPMediaLibrary`,
//! `MPMediaItemCollection`, `MPMediaPropertyPredicate`, and `MPVolumeView`.
//!
//! Uses `super::CmTime`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry::Size`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.

use std::sync::Once;

use super::CmTime;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

#[own_test]
fn audio_session_audio_player_av_player_and_movie_extras_round_trip() {
    setup();
    let session = runtime::send(runtime::class_named("AVAudioSession"), "sharedInstance", &[]);
    let mut error: Id = 0x1234;
    let category = string::make("AVAudioSessionCategoryPlayback");
    let set_ok = runtime::send(
        session,
        "setCategory:withOptions:error:",
        &[category, 0x3, (&mut error as *mut Id) as usize],
    );
    assert_eq!(set_ok & 0xFF, 1);
    assert_eq!(runtime::send(session, "categoryOptions", &[]), 0x3);

    let mode = string::make("AVAudioSessionModeMoviePlayback");
    assert_eq!(
        runtime::send(session, "setMode:error:", &[mode, (&mut error as *mut Id) as usize]) & 0xFF,
        1
    );
    assert_eq!(error, 0);
    assert_eq!(
        string::get(runtime::send(session, "mode", &[])),
        "AVAudioSessionModeMoviePlayback"
    );

    let route = runtime::send(session, "currentRoute", &[]);
    let outputs = collections::array_items(runtime::send(route, "outputs", &[]));
    assert_eq!(outputs.len(), 1);
    assert_eq!(string::get(runtime::send(outputs[0], "portType", &[])), "Speaker");

    let set_gain_selector = runtime::sel("setInputGain:error:");
    let set_gain: extern "C" fn(Id, Sel, f32, *mut Id) -> bool =
        unsafe { std::mem::transmute(runtime::imp_for(session, set_gain_selector).expect("setInputGain:error:")) };
    error = 0x5678;
    assert!(!set_gain(session, set_gain_selector, 0.5, &mut error));
    assert_eq!(error, 0);

    let audio_player = runtime::alloc_instance(runtime::class_named("AVAudioPlayer"));
    runtime::send(audio_player, "setMeteringEnabled:", &[1]);
    assert_eq!(runtime::send(audio_player, "isMeteringEnabled", &[]) & 0xFF, 1);
    let average_selector = runtime::sel("averagePowerForChannel:");
    let average: extern "C" fn(Id, Sel, usize) -> f32 =
        unsafe { std::mem::transmute(runtime::imp_for(audio_player, average_selector).expect("averagePower")) };
    assert_eq!(average(audio_player, average_selector, 0), -160.0);
    let set_rate_selector = runtime::sel("setRate:");
    let set_rate: extern "C" fn(Id, Sel, f32) =
        unsafe { std::mem::transmute(runtime::imp_for(audio_player, set_rate_selector).expect("setRate:")) };
    let get_rate_selector = runtime::sel("rate");
    let get_rate: extern "C" fn(Id, Sel) -> f32 =
        unsafe { std::mem::transmute(runtime::imp_for(audio_player, get_rate_selector).expect("rate")) };
    set_rate(audio_player, set_rate_selector, 4.0);
    assert_eq!(get_rate(audio_player, get_rate_selector), 2.0);
    assert_ne!(runtime::send(audio_player, "settings", &[]), 0);

    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/tmp/phase_seven_intro.mp4")],
    );
    let video = runtime::send(runtime::class_named("AVPlayer"), "playerWithURL:", &[url]);
    assert_ne!(video, 0);
    assert_ne!(runtime::send(video, "currentItem", &[]), 0);
    runtime::send(video, "setActionAtItemEnd:", &[2]);
    assert_eq!(runtime::send(video, "actionAtItemEnd", &[]), 2);
    let periodic_selector = runtime::sel("addPeriodicTimeObserverForInterval:queue:usingBlock:");
    let add_periodic: extern "C" fn(Id, Sel, CmTime, usize, usize) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(video, periodic_selector).expect("addPeriodic")) };
    let token = add_periodic(video, periodic_selector, CmTime::valid(1, 30), 0, 0);
    assert_ne!(token, 0);
    runtime::send(video, "removeTimeObserver:", &[token]);

    let movie = runtime::send(
        runtime::send(runtime::class_named("MPMoviePlayerController"), "alloc", &[]),
        "initWithContentURL:",
        &[url],
    );
    let initial_selector = runtime::sel("initialPlaybackTime");
    let get_initial: extern "C" fn(Id, Sel) -> f64 =
        unsafe { std::mem::transmute(runtime::imp_for(movie, initial_selector).expect("initialPlaybackTime")) };
    assert_eq!(get_initial(movie, initial_selector), -1.0);
    let set_initial_selector = runtime::sel("setInitialPlaybackTime:");
    let set_initial: extern "C" fn(Id, Sel, f64) =
        unsafe { std::mem::transmute(runtime::imp_for(movie, set_initial_selector).expect("setInitialPlaybackTime:")) };
    set_initial(movie, set_initial_selector, 12.5);
    assert_eq!(get_initial(movie, initial_selector), 12.5);
    assert_eq!(runtime::send(movie, "readyForDisplay", &[]) & 0xFF, 1);
    assert_eq!(runtime::send(movie, "movieMediaTypes", &[]), 3);
}

#[own_test]
fn music_player_media_query_library_collection_and_volume_view_work_offline() {
    setup();
    let app_player = runtime::send(
        runtime::class_named("MPMusicPlayerController"),
        "applicationMusicPlayer",
        &[],
    );
    let ipod_player = runtime::send(runtime::class_named("MPMusicPlayerController"), "iPodMusicPlayer", &[]);
    assert_ne!(app_player, 0);
    assert_ne!(ipod_player, 0);
    assert_ne!(app_player, ipod_player);

    let songs = runtime::send(runtime::class_named("MPMediaQuery"), "songsQuery", &[]);
    assert!(collections::array_items(runtime::send(songs, "items", &[])).is_empty());
    let predicate = runtime::send(
        runtime::class_named("MPMediaPropertyPredicate"),
        "predicateWithValue:forProperty:",
        &[string::make("Title"), string::make("title")],
    );
    runtime::send(songs, "addFilterPredicate:", &[predicate]);
    assert_eq!(
        runtime::send(runtime::send(songs, "filterPredicates", &[]), "count", &[]),
        2
    );
    runtime::send(songs, "removeFilterPredicate:", &[predicate]);
    assert_eq!(
        runtime::send(runtime::send(songs, "filterPredicates", &[]), "count", &[]),
        1
    );

    runtime::send(app_player, "setQueueWithQuery:", &[songs]);
    runtime::send(app_player, "play", &[]);
    assert_eq!(runtime::send(app_player, "playbackState", &[]), 0);

    let first = runtime::alloc_instance(runtime::class_named("MPMediaItem"));
    let second = runtime::alloc_instance(runtime::class_named("MPMediaItem"));
    let array = collections::array_from(&[first, second]);
    let collection = runtime::send(
        runtime::class_named("MPMediaItemCollection"),
        "collectionWithItems:",
        &[array],
    );
    counted::release(array);
    assert_eq!(runtime::send(collection, "count", &[]), 2);
    assert_eq!(runtime::send(collection, "representativeItem", &[]), first);

    runtime::send(app_player, "setQueueWithItemCollection:", &[collection]);
    assert_eq!(runtime::send(app_player, "nowPlayingItem", &[]), first);
    assert_eq!(runtime::send(app_player, "indexOfNowPlayingItem", &[]), 0);
    runtime::send(app_player, "play", &[]);
    assert_eq!(runtime::send(app_player, "playbackState", &[]), 1);
    runtime::send(app_player, "skipToNextItem", &[]);
    assert_eq!(runtime::send(app_player, "nowPlayingItem", &[]), second);
    assert_eq!(runtime::send(app_player, "indexOfNowPlayingItem", &[]), 1);
    runtime::send(app_player, "pause", &[]);
    assert_eq!(runtime::send(app_player, "playbackState", &[]), 2);
    runtime::send(app_player, "stop", &[]);
    assert_eq!(runtime::send(app_player, "playbackState", &[]), 0);

    let library = runtime::send(runtime::class_named("MPMediaLibrary"), "defaultMediaLibrary", &[]);
    assert_ne!(runtime::send(library, "lastModifiedDate", &[]), 0);

    let volume_view = runtime::send(
        runtime::send(runtime::class_named("MPVolumeView"), "alloc", &[]),
        "init",
        &[],
    );
    let fit_selector = runtime::sel("sizeThatFits:");
    let fit: extern "C" fn(Id, Sel, Size) -> Size =
        unsafe { std::mem::transmute(runtime::imp_for(volume_view, fit_selector).expect("sizeThatFits:")) };
    let fitted = fit(
        volume_view,
        fit_selector,
        Size {
            width: 0.0,
            height: 0.0,
        },
    );
    assert_eq!(fitted.width, 160.0);
    assert_eq!(fitted.height, 28.0);
}

//! Unit tests for audio sessions, `AVPlayer` KVC status boxing, and `MPMoviePlayerController`.
//!
//! Compiled under `#[cfg(test)]` by `super::mod`. Uses `super::{audio_session, movie_player}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, `crate::fw::{collections,
//! invocation, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: shared test event logs, unit tests for audio-session properties, player
//! status boxing, audio interruptions, and movie player notifications, and callback helpers.

use super::audio_session::{audio_session_get_property, audio_session_initialize, four_byte_code, interrupt_now};
use super::movie_player::set_notices_at_once;
use super::video_player::CmTime;
use crate::apple::core_data::{collections, invocation, run_loop, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{BlockHeader, MALLOC_BLOCK_CLASS};
use crate::loader::run;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, Once};

static INTERRUPTIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static MOVIE_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Sound engines (FMOD) ask whether a microphone is there before starting; the answer is no.
#[test]
fn audio_session_says_no_input_is_available() {
    let mut available = 7u32;
    let mut size = 4u32;
    let result = audio_session_get_property(
        four_byte_code(b"aiav"),
        &mut size,
        &mut available as *mut u32 as *mut u8,
    );
    assert_eq!(result, 0, "kAudioSessionProperty_AudioInputAvailable was refused");
    assert_eq!((available, size), (0, 4));
}

/// Verifies `AVPlayerItem` and `AVPlayer` status values are boxed as `NSNumber` through KVC.
///
/// Both `status` getters must carry `NSInteger` Objective-C type encodings so observers asking for
/// the initial value receive an `NSNumber` rather than raw integer `1`.
#[test]
fn player_status_is_boxed_as_number() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/nothing.m4v")],
    );
    let item = runtime::send(runtime::class_named("AVPlayerItem"), "playerItemWithURL:", &[url]);
    let player = runtime::send(runtime::class_named("AVPlayer"), "playerWithPlayerItem:", &[item]);
    for object in [item, player] {
        let class = runtime::lock().class_of(object);
        assert_eq!(
            invocation::method_types(class, runtime::sel("status")).as_deref(),
            Some("q@:"),
            "status has no NSInteger types"
        );
        let status = runtime::send(object, "valueForKey:", &[string::make("status")]);
        assert!(
            collections::is_number(status) && collections::number_as_i64(status) == 1,
            "status boxed as a number"
        );
    }
}

/// Verifies audio-focus loss and regain deliver iOS interruptions in listener, delegate, notice order.
///
/// The C listener from `AudioSessionInitialize` hears begin (`1`) and end (`0`), the
/// `AVAudioSession` delegate hears `beginInterruption` and `endInterruptionWithFlags:`, and
/// observers hear `AVAudioSessionInterruptionNotification`.
///
/// Duplicate losses while interrupted, or gains without an active interruption, emit nothing.
#[test]
fn losing_audio_focus_interrupts_the_audio_session() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let delegate = define_class("InterruptionTestDelegate", "NSObject", 8);
        methods(
            delegate,
            &[
                ("beginInterruption", delegate_begin as usize),
                ("endInterruptionWithFlags:", delegate_end as usize),
                ("heard:", interruption_heard as usize),
            ],
        );
    });
    let heard = || std::mem::take(&mut *INTERRUPTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    assert_eq!(audio_session_initialize(0, 0, native_listener as usize, 0x55), 0);
    let session = runtime::send(runtime::class_named("AVAudioSession"), "sharedInstance", &[]);
    let delegate = runtime::alloc_instance(runtime::class_named("InterruptionTestDelegate"));
    runtime::send(session, "setDelegate:", &[delegate]);
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    let name = string::make("AVAudioSessionInterruptionNotification");
    runtime::send(
        center,
        "addObserver:selector:name:object:",
        &[delegate, runtime::sel("heard:"), name, session],
    );

    interrupt_now(true, false);
    assert_eq!(
        heard(),
        ["listener 0x55 1", "beginInterruption", "notification type 1 option -1"]
    );
    interrupt_now(true, false);
    assert!(heard().is_empty(), "already interrupted");
    interrupt_now(false, true);
    assert_eq!(
        heard(),
        [
            "listener 0x55 0",
            "endInterruptionWithFlags: 1",
            "notification type 0 option 1"
        ]
    );
    interrupt_now(false, true);
    assert!(heard().is_empty(), "not interrupted");
    runtime::send(center, "removeObserver:", &[delegate]);
    runtime::send(session, "setDelegate:", &[0]);
}

/// Verifies `MPMoviePlayerController` posts load, duration, preload, and playback-state notices.
#[test]
fn the_movie_player_posts_load_and_playback_state_changes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let listener = define_class("MovieTestListener", "NSObject", 8);
        methods(listener, &[("heard:", movie_heard as usize)]);
    });
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/nowhere/movie.mp4")],
    );
    let movie = runtime::send(
        runtime::send(runtime::class_named("MPMoviePlayerController"), "alloc", &[]),
        "initWithContentURL:",
        &[url],
    );
    let listener = runtime::alloc_instance(runtime::class_named("MovieTestListener"));
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(
        center,
        "addObserver:selector:name:object:",
        &[listener, runtime::sel("heard:"), 0, movie],
    );
    set_notices_at_once(true);
    runtime::send(movie, "setShouldAutoplay:", &[0]);
    runtime::send(movie, "prepareToPlay", &[]);
    runtime::send(movie, "pause", &[]);
    runtime::send(movie, "pause", &[]);
    runtime::send(movie, "stop", &[]);
    let wanted = [
        "MPMoviePlayerLoadStateDidChangeNotification",
        "MPMovieDurationAvailableNotification",
        "MPMoviePlayerContentPreloadDidFinishNotification",
        "MPMoviePlayerPlaybackStateDidChangeNotification",
        "MPMoviePlayerPlaybackStateDidChangeNotification",
    ];
    assert_eq!(
        *MOVIE_HEARD.lock().unwrap(),
        wanted,
        "a pause while paused changes nothing"
    );
    // A new movie in a paused player stops (announced). Not a playing one: with no video screen,
    // play ends immediately on the main loop, which other tests run.
    runtime::send(movie, "pause", &[]);
    MOVIE_HEARD.lock().unwrap().clear();
    let other = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/nowhere/other.mp4")],
    );
    runtime::send(movie, "setContentURL:", &[other]);
    assert_eq!(runtime::send(movie, "playbackState", &[]), 0, "stopped");
    assert_eq!(
        *MOVIE_HEARD.lock().unwrap(),
        ["MPMoviePlayerPlaybackStateDidChangeNotification"]
    );
    set_notices_at_once(false);
}

/// Verifies `MPMoviePlayerViewController` owns a fullscreen `MPMoviePlayerController` and supports presentation.
#[test]
fn movie_player_view_controller_wraps_player_and_presents() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/nowhere/intro.mp4")],
    );
    let subclass = define_class("TestVideoViewController", "MPMoviePlayerViewController", 8);
    let controller = runtime::send(runtime::send(subclass, "alloc", &[]), "initWithContentURL:", &[url]);
    assert_ne!(controller, 0);
    let player = runtime::send(controller, "moviePlayer", &[]);
    assert_ne!(player, 0);
    assert_eq!(runtime::send(player, "contentURL", &[]), url);
    assert_eq!(runtime::send(player, "controlStyle", &[]), 2);
    assert_eq!(
        runtime::send(controller, "view", &[]),
        runtime::send(player, "view", &[])
    );
    runtime::send(player, "setShouldAutoplay:", &[0]);
    let host = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(host, "presentMoviePlayerViewControllerAnimated:", &[controller]);
    assert_eq!(runtime::send(host, "presentedViewController", &[]), controller);
    runtime::send(host, "dismissMoviePlayerViewControllerAnimated", &[]);
    assert_eq!(runtime::send(host, "presentedViewController", &[]), 0);
}

extern "C" fn native_listener(data: usize, state: u32) {
    INTERRUPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(format!("listener {data:#x} {state}"));
}

/// Verifies `AVPlayerItem` and `AVPlayer` `seekToTime:` update `currentTime` and invoke completion blocks.
#[test]
fn player_item_and_player_seek_to_time_update_current_time() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/loop.m4v")],
    );
    let item = runtime::send(runtime::class_named("AVPlayerItem"), "playerItemWithURL:", &[url]);
    let player = runtime::send(runtime::class_named("AVPlayer"), "playerWithPlayerItem:", &[item]);

    let seek_selector = runtime::sel("seekToTime:");
    let current_selector = runtime::sel("currentTime");
    let item_seek: extern "C" fn(Id, Sel, CmTime) =
        unsafe { std::mem::transmute(runtime::imp_for(item, seek_selector).expect("AVPlayerItem seekToTime:")) };
    let player_current: extern "C" fn(Id, Sel) -> CmTime =
        unsafe { std::mem::transmute(runtime::imp_for(player, current_selector).expect("AVPlayer currentTime")) };
    let target = CmTime::valid(1200, 600);
    item_seek(item, seek_selector, target);
    let observed = player_current(player, current_selector);
    assert_eq!((observed.seconds() * 10.0).round() as i64, 20);

    static FINISHED: AtomicU8 = AtomicU8::new(0);
    extern "C" fn seek_done(_block: usize, finished: u8) {
        FINISHED.store(finished, Ordering::SeqCst);
    }
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, 0];
    let block = BlockHeader {
        isa: &raw const MALLOC_BLOCK_CLASS as usize,
        flags: 1 << 28,
        reserved: 0,
        invoke: seek_done as usize,
        descriptor: &DESCRIPTOR,
    };
    let completion_selector = runtime::sel("seekToTime:completionHandler:");
    let player_seek: extern "C" fn(Id, Sel, CmTime, usize) = unsafe {
        std::mem::transmute(
            runtime::imp_for(player, completion_selector).expect("AVPlayer seekToTime:completionHandler:"),
        )
    };
    player_seek(
        player,
        completion_selector,
        CmTime::valid(300, 600),
        &block as *const BlockHeader as usize,
    );
    run_loop::run_main_loop_briefly();
    assert_eq!(FINISHED.load(Ordering::SeqCst), 1);
    let after_player_seek = player_current(player, current_selector);
    assert_eq!((after_player_seek.seconds() * 10.0).round() as i64, 5);
}

extern "C" fn delegate_begin(_this: Id, _selector: Sel) {
    INTERRUPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push("beginInterruption".into());
}

extern "C" fn delegate_end(_this: Id, _selector: Sel, flags: usize) {
    INTERRUPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(format!("endInterruptionWithFlags: {flags}"));
}

extern "C" fn interruption_heard(_this: Id, _selector: Sel, notification: Id) {
    let info = runtime::send(notification, "userInfo", &[]);
    let number = |key: &str| {
        let value = collections::dictionary_get(info, string::make(key));
        if value == 0 {
            -1
        } else {
            runtime::send(value, "integerValue", &[]) as isize
        }
    };
    let text = format!(
        "notification type {} option {}",
        number("AVAudioSessionInterruptionTypeKey"),
        number("AVAudioSessionInterruptionOptionKey")
    );
    INTERRUPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(text);
}

extern "C" fn movie_heard(_this: Id, _selector: Sel, notification: Id) {
    // Never panic here: unwinding from C would abort the test run.
    MOVIE_HEARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(string::get(runtime::send(notification, "name", &[])));
}

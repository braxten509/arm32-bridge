//! A video screen for runs on a PC that shows nothing but keeps time, so that games behave as with a real one.
//!
//! Used by `ios/src/main.rs` when `IOS_VIDEO_SECONDS` says how long every video lasts; without it videos are
//! skipped at once. Uses `crate::apple::media::media`, as the phone app does.
//!
//! Main parts, in order: `Playing`, `register`, the clock's thread, and what a game can ask of the screen.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::apple::media::media::{
    set_video_screen, video_clock, video_ended, video_prepared, video_seek_finished, VideoScreen,
};

/// How often the game hears where its video is.
const TURN: Duration = Duration::from_millis(50);

/// The one video on, if any.
struct Playing {
    token: u64,
    prepared: bool,
    paused: bool,
    seconds: f64,
}

static NOW: Mutex<Option<Playing>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

/// Gives games this screen, on which every video lasts `length` seconds.
pub fn register(length: f64) {
    set_video_screen(VideoScreen {
        show,
        seek,
        pause: |token| set_paused(token, true),
        resume: |token| set_paused(token, false),
        stop,
        volume: |_, _| {},
    });
    std::thread::spawn(move || keep_time(length));
}

fn now() -> MutexGuard<'static, Option<Playing>> {
    NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn host_time() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

fn keep_time(length: f64) {
    let mut before = Instant::now();
    loop {
        let mut playing = now();
        while playing.is_none() {
            playing = CHANGED.wait(playing).unwrap_or_else(|poisoned| poisoned.into_inner());
            before = Instant::now();
        }
        playing = CHANGED
            .wait_timeout(playing, TURN)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0;
        let passed = before.elapsed().as_secs_f64();
        before = Instant::now();
        let Some(current) = playing.as_mut() else { continue };
        let first = !std::mem::replace(&mut current.prepared, true);
        if !current.paused {
            current.seconds += passed;
        }
        let (token, seconds, paused) = (current.token, current.seconds, current.paused);
        let ended = seconds >= length;
        if ended {
            *playing = None;
        }
        // The game may ask for something while it hears these.
        drop(playing);
        if first {
            video_prepared(token);
        }
        video_clock(token, (seconds * 1e6) as i64, host_time(), f64::from(u8::from(!paused)));
        if ended {
            video_ended(token, false);
        }
    }
}

fn show(path: &str, token: u64, milliseconds: i64) -> bool {
    eprintln!("pretend video {token}: {path}");
    *now() = Some(Playing {
        token,
        prepared: false,
        paused: false,
        seconds: milliseconds as f64 / 1000.0,
    });
    CHANGED.notify_all();
    true
}

fn seek(token: u64, number: u64, milliseconds: i64) -> bool {
    match now().as_mut().filter(|current| current.token == token) {
        Some(current) => current.seconds = milliseconds as f64 / 1000.0,
        None => return false,
    }
    // Told from another thread, as on the phone: the game still holds on to its video here.
    std::thread::spawn(move || video_seek_finished(token, number, true));
    true
}

fn set_paused(token: u64, paused: bool) {
    if let Some(current) = now().as_mut().filter(|current| current.token == token) {
        current.paused = paused;
    }
}

fn stop(token: u64) {
    let mut playing = now();
    if playing.as_ref().is_some_and(|current| current.token == token) {
        *playing = None;
    }
}

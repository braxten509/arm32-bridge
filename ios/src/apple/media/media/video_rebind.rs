//! Re-attaches an active Android `VideoView` overlay after an activity rebuild.
//!
//! Used by `super::video_player` (to remember the currently playing file path) and
//! `crate::loader::android_configuration` (`rebind_video_screen`) when Android recreates
//! `IosGameActivity` while the iOS engine keeps running.
//!
//! Uses `super::{playback, showing, send_volume, video_ended, NEXT_TOKEN, VIDEO_SCREEN}` to settle
//! any in-flight seek once with `finished = false` and restart playback at the current position.

use std::sync::atomic::Ordering;
use std::sync::Mutex;

static SHOWING_PATH: Mutex<Option<String>> = Mutex::new(None);

/// Registers the phone app's video player callbacks once at startup.
pub fn set_video_screen(screen: super::VideoScreen) {
    let _ = super::VIDEO_SCREEN.set(screen);
}

/// Reports whether the phone's video player is currently showing a video under iOS views.
pub fn video_showing() -> bool {
    super::showing().is_some()
}

/// Records or clears the media path currently shown on Android's native video overlay.
pub(super) fn set_showing_path(path: Option<String>) {
    *SHOWING_PATH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = path;
}

/// Re-attaches an active video to a newly rebuilt Android activity at its current playback position.
pub fn rebind_video_screen() {
    let Some(screen) = super::VIDEO_SCREEN.get() else {
        return;
    };
    let rebound = {
        let mut active = super::showing();
        let Some(current) = active.as_mut() else {
            return;
        };
        let path = SHOWING_PATH
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(path) = path else {
            return;
        };
        let token = super::NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        current.token = token;
        (token, current.player, current.item, current.paused, path)
    };
    let (token, player, item, paused, path) = rebound;
    super::playback::settle_pending_seek(item);
    let start_milliseconds = (super::playback::seconds_now(item).max(0.0) * 1000.0) as i64;
    if (screen.show)(&path, token, start_milliseconds) {
        super::send_volume(player);
        if paused {
            (screen.pause)(token);
        }
    } else {
        super::video_ended(token, true);
    }
}

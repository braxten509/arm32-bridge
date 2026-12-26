//! Joins the phone app's video player and the game's `AVPlayer`.
//!
//! `register` is called by `super::android` when a game starts; the app's own calls arrive here
//! straight from Java. Uses `super::android` to call the activity and `crate::apple::media::media`.
//!
//! Main parts, in order: `register`, what the app tells of its video, and what the game asks of it.

use jni_sys::*;
use std::ffi::CStr;

use super::android::{call_activity, current_java_environment};

/// Lets games show their videos in the app.
pub(super) fn register() {
    crate::apple::media::media::set_video_screen(crate::apple::media::media::VideoScreen {
        show: show_video,
        seek: seek_video,
        pause: pause_video,
        resume: resume_video,
        stop: stop_video,
        volume: video_volume,
    });
}

/// Notifies the iOS video layer that playback for `token` ended or failed.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeVideoEnded(
    _environment: *mut JNIEnv,
    _activity: jobject,
    token: jlong,
    failed: jboolean,
) {
    crate::apple::media::media::video_ended(token as u64, failed != 0);
}

/// Reports that the platform successfully prepared this item.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeVideoPrepared(
    _environment: *mut JNIEnv,
    _activity: jobject,
    token: jlong,
) {
    crate::apple::media::media::video_prepared(token as u64);
}

/// Updates the monotonic anchor for the phone player's current media time.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeVideoClock(
    _environment: *mut JNIEnv,
    _activity: jobject,
    token: jlong,
    micros: jlong,
    host: jlong,
    rate: jfloat,
) {
    crate::apple::media::media::video_clock(token as u64, micros, host as u64, f64::from(rate));
}

/// Acknowledges a seek after the platform has finished or rejected it.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeVideoSeekFinished(
    _environment: *mut JNIEnv,
    _activity: jobject,
    token: jlong,
    number: jlong,
    finished: jboolean,
) {
    crate::apple::media::media::video_seek_finished(token as u64, number as u64, finished != 0);
}

fn show_video(path: &str, token: u64, milliseconds: i64) -> bool {
    unsafe {
        let Some((environment, _)) = current_java_environment() else {
            return false;
        };
        let Ok(text) = std::ffi::CString::new(path) else {
            return false;
        };
        let functions = &**environment;
        let string = (functions.NewStringUTF.unwrap())(environment, text.as_ptr());
        let shown = call_activity(
            c"playVideo",
            c"(Ljava/lang/String;JJ)V",
            &[
                jvalue { l: string },
                jvalue { j: token as jlong },
                jvalue { j: milliseconds },
            ],
        );
        (functions.DeleteLocalRef.unwrap())(environment, string);
        shown
    }
}

fn video_call(name: &CStr, token: u64) {
    unsafe {
        call_activity(name, c"(J)V", &[jvalue { j: token as jlong }]);
    }
}

fn seek_video(token: u64, number: u64, milliseconds: i64) -> bool {
    unsafe {
        call_activity(
            c"seekVideo",
            c"(JJJ)V",
            &[
                jvalue { j: token as jlong },
                jvalue { j: number as jlong },
                jvalue { j: milliseconds },
            ],
        )
    }
}

fn pause_video(token: u64) {
    video_call(c"pauseVideo", token);
}

fn resume_video(token: u64) {
    video_call(c"resumeVideo", token);
}

fn video_volume(token: u64, volume: f32) {
    unsafe {
        call_activity(
            c"videoVolume",
            c"(JF)V",
            &[jvalue { j: token as jlong }, jvalue { f: volume }],
        );
    }
}

fn stop_video(token: u64) {
    video_call(c"stopVideo", token);
}

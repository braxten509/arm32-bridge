//! Joins the phone app's microphone (`IosMicrophone.kt`) and the game's side of it.
//!
//! The app's calls arrive here straight from Java, on its recording thread. Uses
//! `crate::apple::audio::microphone`; what the game asks of the app goes through the phone services' door.
//!
//! Main parts, in order: the recorded sound and its delay, whether it records, and the player leaving.

use jni_sys::*;

use crate::apple::audio::microphone;

/// `frames` frames of 16 bits, one channel, at the start of a direct buffer that stays while the call lasts.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosMicrophoneNatives_heard(
    environment: *mut JNIEnv,
    _natives: jobject,
    buffer: jobject,
    frames: jint,
) {
    let functions = &**environment;
    let (Some(address), Some(capacity)) = (functions.GetDirectBufferAddress, functions.GetDirectBufferCapacity) else {
        return;
    };
    let (start, length) = (address(environment, buffer), capacity(environment, buffer));
    let frames = frames.max(0) as usize;
    if start.is_null() || (length.max(0) as usize) < frames * size_of::<i16>() {
        return;
    }
    microphone::phone_heard(std::slice::from_raw_parts(start as *const i16, frames));
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosMicrophoneNatives_delay(
    _environment: *mut JNIEnv,
    _natives: jobject,
    nanos: jlong,
) {
    microphone::phone_delay(nanos);
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosMicrophoneNatives_running(
    _environment: *mut JNIEnv,
    _natives: jobject,
    running: jboolean,
) {
    microphone::phone_recording(running != JNI_FALSE);
}

#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosMicrophoneNatives_away(
    _environment: *mut JNIEnv,
    _natives: jobject,
    away: jboolean,
) {
    microphone::phone_away(away != JNI_FALSE);
}

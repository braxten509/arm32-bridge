//! Joins the phone app's camera and the game's capture classes.
//!
//! The app's calls arrive here straight from Java (IosPhoneViews.kt). Uses `super::android` to call the activity
//! and `crate::apple::media::video_assets::capture`.
//!
//! Main parts, in order: the start, what the game asks of the camera, answers, exposure, pictures and photos.

use jni_sys::*;

use super::android::{call_activity_on, current_java_activity};
use super::java_text::java_units;
use crate::apple::media::video_assets::capture::{self, Planes};

/// Stands between the words of a command.
const BETWEEN: &str = "\u{1f}";

unsafe fn text_of(environment: *mut JNIEnv, text: jstring) -> String {
    String::from_utf16_lossy(&java_units(environment, text))
}

/// Tells before the game starts which cameras the phone has, and whether Game Bridge may use them.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_available(
    environment: *mut JNIEnv,
    _natives: jobject,
    cameras: jstring,
    allowed: jboolean,
) {
    capture::set_cameras(&text_of(environment, cameras), allowed != JNI_FALSE, ask);
}

/// Commands are plain letters and numbers.
fn ask(command: &str, words: &[&str]) -> bool {
    let (Ok(command), Ok(words)) = (
        std::ffi::CString::new(command),
        std::ffi::CString::new(words.join(BETWEEN)),
    ) else {
        return false;
    };
    unsafe {
        let Some(java) = current_java_activity() else {
            return false;
        };
        let environment = java.environment;
        let functions = &**environment;
        let (Some(new_string), Some(delete)) = (functions.NewStringUTF, functions.DeleteLocalRef) else {
            return false;
        };
        let texts = [command, words].map(|text| new_string(environment, text.as_ptr()));
        let done = call_activity_on(
            &java,
            c"camera",
            c"(Ljava/lang/String;Ljava/lang/String;)V",
            &texts.map(|text| jvalue { l: text }),
        );
        texts.into_iter().for_each(|text| delete(environment, text));
        done
    }
}

/// The player's answer to Android's own question.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_answer(
    _environment: *mut JNIEnv,
    _natives: jobject,
    allowed: jboolean,
) {
    capture::android_answered(allowed != JNI_FALSE);
}

/// The bytes of a direct buffer, which stay while Java's call lasts.
unsafe fn plane<'a>(environment: *mut JNIEnv, buffer: jobject) -> &'a [u8] {
    let functions = &**environment;
    let (Some(address), Some(capacity)) = (functions.GetDirectBufferAddress, functions.GetDirectBufferCapacity) else {
        return &[];
    };
    let (start, length) = (address(environment, buffer), capacity(environment, buffer));
    if start.is_null() || length <= 0 {
        return &[];
    }
    std::slice::from_raw_parts(start as *const u8, length as usize)
}

/// How the camera of a session exposes its pictures from now on.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_exposure(
    _environment: *mut JNIEnv,
    _natives: jobject,
    session: jlong,
    seconds: jdouble,
    sensitivity: jint,
    aperture: jfloat,
) {
    let exposure = capture::Exposure {
        seconds,
        sensitivity: f64::from(sensitivity),
        aperture: f64::from(aperture),
    };
    capture::exposed(session as u64, exposure);
}

/// A picture for session `session`: its size, and brightness, blue and red with the bytes from one row to
/// the next and, for the colors, from one value to the next.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_frame(
    environment: *mut JNIEnv,
    _natives: jobject,
    session: jlong,
    time: jlong,
    width: jint,
    height: jint,
    luma: jobject,
    luma_row: jint,
    blue: jobject,
    red: jobject,
    color_row: jint,
    color_step: jint,
) {
    let planes = Planes {
        width: width as usize,
        height: height as usize,
        luma: plane(environment, luma),
        luma_row: luma_row as usize,
        blue: plane(environment, blue),
        red: plane(environment, red),
        color_row: color_row as usize,
        color_step: color_step as usize,
    };
    capture::frame_came(session as u64, &planes, time);
}

/// Photo `number` as a JPEG file, or `null` when there is none.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_photo(
    environment: *mut JNIEnv,
    _natives: jobject,
    number: jlong,
    jpeg: jbyteArray,
) {
    let functions = &**environment;
    let bytes = match (functions.GetArrayLength, functions.GetByteArrayRegion) {
        (Some(length), Some(copy)) if !jpeg.is_null() => {
            let mut bytes = vec![0u8; length(environment, jpeg) as usize];
            copy(
                environment,
                jpeg,
                0,
                bytes.len() as jsize,
                bytes.as_mut_ptr() as *mut jbyte,
            );
            Some(bytes)
        }
        _ => None,
    };
    capture::photo_came(number as u64, bytes);
}

/// The camera of a session stopped by itself.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_failed(
    environment: *mut JNIEnv,
    _natives: jobject,
    session: jlong,
    problem: jstring,
) {
    capture::failed(session as u64, &text_of(environment, problem));
}

/// The player left the game, which takes the camera from it, or came back.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosCameraNatives_away(
    _environment: *mut JNIEnv,
    _natives: jobject,
    session: jlong,
    away: jboolean,
) {
    capture::interrupted(session as u64, away != JNI_FALSE);
}

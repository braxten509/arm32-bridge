//! Asks the Android app to open its photo picker, and takes the chosen files back.
//!
//! Used by `apple::services::photos_ui`. Uses `super::android`'s calls into the game activity; on the
//! other side is `IosPhotoPicker.kt`.
//!
//! Main parts, in order: `pick_media` and the answer from Java.

use jni_sys::{jint, jlong, jobject, jstring, jvalue, JNIEnv};

use super::android::{call_activity_on, current_java_activity, java_string};

/// Opens the picker for pictures, videos or (with an empty `kinds`) both; `limit` 0 is no limit.
/// False where there is no Android app to open one.
pub(crate) fn pick_media(token: u64, kinds: &str, limit: i32) -> bool {
    let Ok(kinds) = std::ffi::CString::new(kinds) else {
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
        let text = new_string(environment, kinds.as_ptr());
        let opened = call_activity_on(
            &java,
            c"pickMedia",
            c"(JLjava/lang/String;I)V",
            &[
                jvalue { j: token as jlong },
                jvalue { l: text },
                jvalue { i: limit as jint },
            ],
        );
        delete(environment, text);
        opened
    }
}

/// The chosen files, one path on each line; an empty text is a closed picker.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeMediaPicked(
    environment: *mut JNIEnv,
    _activity: jobject,
    token: jlong,
    files: jstring,
) {
    let files = if files.is_null() {
        String::new()
    } else {
        // Java passes a live string of this environment.
        unsafe { java_string(environment, files) }
    };
    let files = files.lines().map(str::to_string).collect();
    crate::apple::services::photos_ui::media_picked(token as u64, files);
}

//! JNI helpers for Android's keyboards: typed text, real keys, and where the one on the screen is.
//!
//! Used by `IosGameActivity` on Android and by unit tests (`type_through_jni`).
//! Uses `jni_sys` and posts typed text onto `crate::apple::core_data::run_loop` for `crate::apple::screens::typing`.
//!
//! Main parts, in order: `java_units` UTF-16 reader, the JNI entry points, and the
//! test-only stand-in JNI table (`type_through_jni`).

#[cfg(feature = "own_tests")]
use std::ffi::c_char;

use jni_sys::*;

/// A Java string's UTF-16 units, as Java holds them (GetStringUTFChars'
/// modified UTF-8 would split an emoji into two halves).
pub unsafe fn java_units(env: *mut JNIEnv, value: jstring) -> Vec<u16> {
    let functions = &**env;
    let length = (functions.GetStringLength.unwrap())(env, value).max(0) as usize;
    let chars = (functions.GetStringChars.unwrap())(env, value, std::ptr::null_mut());
    if chars.is_null() {
        return Vec::new();
    }
    let units = std::slice::from_raw_parts(chars, length).to_vec();
    (functions.ReleaseStringChars.unwrap())(env, value, chars);
    units
}

/// nativeType(text): letters typed on the phone's keyboard, "\b" for
/// delete and "\n" for return (fw/typing.rs).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeType(
    env: *mut JNIEnv,
    _this: jobject,
    typed: jstring,
) {
    let units = java_units(env, typed);
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::typing::type_java_text(&units)
    })));
}

/// Delivers a single Android IME deletion request.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeDeleteText(
    _environment: *mut JNIEnv,
    _activity: jobject,
    before: jint,
    after: jint,
    by_code_point: jboolean,
) {
    if before > 0 || after > 0 {
        crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
            crate::apple::screens::typing::delete_java_text(
                before.max(0) as usize,
                after.max(0) as usize,
                by_code_point != 0,
            );
        })));
    }
}

/// nativeKey(...) of `IosKeys.kt`: a key of a real keyboard went down or came up.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn Java_dev_braxten_gamebridge_IosKeysKt_nativeKey(
    _environment: *mut JNIEnv,
    _file: jclass,
    code: jint,
    down: jboolean,
    repeated: jboolean,
    cancelled: jboolean,
    meta: jint,
    letter: jint,
    plain: jint,
) {
    let key = crate::apple::screens::controls::KeyFromPhone {
        code,
        down: down != 0,
        repeated: repeated != 0,
        cancelled: cancelled != 0,
        meta: meta as u32,
        letter: letter as u32,
        plain: plain as u32,
    };
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::controls::hardware_key(key)
    })));
}

/// Reports the keyboard's top edge in window pixels, with a negative value when it hides.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeKeyboardTop(
    _environment: *mut JNIEnv,
    _activity: jobject,
    top: jint,
    width: jint,
    height: jint,
) {
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        let edge = (top >= 0).then(|| crate::apple::screens::touch::window_to_points(0.0, top as f64, width, height).y);
        crate::apple::screens::typing::keyboard_reaches(edge);
    })));
}

/// For tests: `text` typed through nativeType with a stand-in JNI table,
/// then the posted typing run on the main loop. Whether every string the
/// table handed out was given back.
#[cfg(feature = "own_tests")]
pub fn type_through_jni(text: &str) -> bool {
    use std::sync::Mutex;
    static HANDED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    unsafe extern "system" fn length(_: *mut JNIEnv, value: jstring) -> jsize {
        (*(value as *const Vec<u16>)).len() as jsize
    }
    unsafe extern "system" fn chars(_: *mut JNIEnv, value: jstring, _: *mut jboolean) -> *const jchar {
        let units = (*(value as *const Vec<u16>)).clone().into_boxed_slice();
        let at = Box::leak(units).as_ptr();
        HANDED.lock().unwrap().push(at as usize);
        at
    }
    unsafe extern "system" fn release(_: *mut JNIEnv, _: jstring, at: *const jchar) {
        HANDED.lock().unwrap().retain(|&address| address != at as usize);
    }
    // Java's modified UTF-8: each UTF-16 unit on its own (an emoji's two halves apart).
    unsafe extern "system" fn utf_chars(_: *mut JNIEnv, value: jstring, _: *mut jboolean) -> *const c_char {
        let mut bytes = Vec::new();
        for &unit in &*(value as *const Vec<u16>) {
            let code = unit as u32;
            match code {
                1..=0x7F => bytes.push(code as u8),
                0..=0x7FF => bytes.extend([0xC0 | (code >> 6) as u8, 0x80 | (code & 0x3F) as u8]),
                _ => bytes.extend([
                    0xE0 | (code >> 12) as u8,
                    0x80 | ((code >> 6) & 0x3F) as u8,
                    0x80 | (code & 0x3F) as u8,
                ]),
            }
        }
        bytes.push(0);
        let at = Box::leak(bytes.into_boxed_slice()).as_ptr() as *const c_char;
        HANDED.lock().unwrap().push(at as usize);
        at
    }
    unsafe extern "system" fn utf_release(_: *mut JNIEnv, _: jstring, at: *const c_char) {
        HANDED.lock().unwrap().retain(|&address| address != at as usize);
    }
    unsafe {
        let mut table: JNINativeInterface_ = std::mem::zeroed();
        table.GetStringLength = Some(length);
        table.GetStringChars = Some(chars);
        table.ReleaseStringChars = Some(release);
        table.GetStringUTFChars = Some(utf_chars);
        table.ReleaseStringUTFChars = Some(utf_release);
        let mut interface: *const JNINativeInterface_ = &table;
        let value: Vec<u16> = text.encode_utf16().collect();
        HANDED.lock().unwrap().clear();
        Java_dev_braxten_gamebridge_IosGameActivity_nativeType(
            &mut interface,
            std::ptr::null_mut(),
            &value as *const Vec<u16> as jstring,
        );
    }
    crate::apple::core_data::run_loop::run_main_loop_briefly();
    HANDED.lock().unwrap().is_empty()
}

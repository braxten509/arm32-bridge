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

/// Commits IME text with Android's `newCursorPosition` semantics.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_commitText(
    environment: *mut JNIEnv,
    _natives: jobject,
    text: jstring,
    new_cursor_position: jint,
) {
    let units = if text.is_null() {
        Vec::new()
    } else {
        java_units(environment, text)
    };
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::typing::commit_java_text(&units, new_cursor_position);
    })));
}

/// Updates composing (marked) text from Android's `InputConnection.setComposingText`.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_setComposingText(
    environment: *mut JNIEnv,
    _natives: jobject,
    text: jstring,
    new_cursor_position: jint,
) {
    let units = if text.is_null() {
        Vec::new()
    } else {
        java_units(environment, text)
    };
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::typing::set_composing_java_text(&units, new_cursor_position);
    })));
}

/// Finishes composing text (`unmarkText`) from Android's `InputConnection.finishComposingText`.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_finishComposingText(
    _environment: *mut JNIEnv,
    _natives: jobject,
) {
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(|| {
        crate::apple::screens::typing::finish_composing_java_text();
    })));
}

/// Updates selection offsets from Android's `InputConnection.setSelection`.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_setSelection(
    _environment: *mut JNIEnv,
    _natives: jobject,
    start: jint,
    end: jint,
) {
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::typing::set_java_selection(start, end);
    })));
}

/// Marks an existing text range as composing from Android's `InputConnection.setComposingRegion`.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_setComposingRegion(
    _environment: *mut JNIEnv,
    _natives: jobject,
    start: jint,
    end: jint,
) {
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        crate::apple::screens::typing::set_java_composing_region(start, end);
    })));
}

/// Returns one atomic binary snapshot of responder traits, selection, and text (empty when secure).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosKeyboardNatives_snapshot(
    environment: *mut JNIEnv,
    _natives: jobject,
) -> jbyteArray {
    let current = crate::apple::screens::typing::snapshot();
    let expose_text = current.known && !current.secure;
    let flags: i32 = i32::from(expose_text)
        | (i32::from(current.supports_text_input) << 1)
        | (i32::from(current.secure) << 2)
        | (i32::from(current.multiline) << 3);
    let content_bytes = current.content_type.as_bytes();
    let text_units: &[u16] = if expose_text { &current.text } else { &[] };
    let mut encoded = Vec::with_capacity(48 + content_bytes.len() + text_units.len() * 2);
    let push_word = |out: &mut Vec<u8>, value: i32| out.extend_from_slice(&value.to_be_bytes());
    push_word(&mut encoded, flags);
    push_word(
        &mut encoded,
        if expose_text { current.selection_start as i32 } else { 0 },
    );
    push_word(&mut encoded, if expose_text { current.selection_end as i32 } else { 0 });
    push_word(&mut encoded, if expose_text { current.marked_start } else { -1 });
    push_word(&mut encoded, if expose_text { current.marked_end } else { -1 });
    push_word(&mut encoded, current.keyboard_type);
    push_word(&mut encoded, current.autocorrection_type);
    push_word(&mut encoded, current.spell_checking_type);
    push_word(&mut encoded, current.autocapitalization_type);
    push_word(&mut encoded, current.return_key_type);
    push_word(&mut encoded, content_bytes.len() as i32);
    encoded.extend_from_slice(content_bytes);
    push_word(&mut encoded, text_units.len() as i32);
    for &unit in text_units {
        encoded.extend_from_slice(&unit.to_be_bytes());
    }
    let functions = &**environment;
    let array = (functions.NewByteArray.unwrap())(environment, encoded.len() as jsize);
    if !array.is_null() && !encoded.is_empty() {
        (functions.SetByteArrayRegion.unwrap())(
            environment,
            array,
            0,
            encoded.len() as jsize,
            encoded.as_ptr() as *const jbyte,
        );
    }
    array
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

//! Android JNI callbacks for pointer, focus keys, accessibility switches, and screen orientation.
//!
//! Used by `super::android` during startup and called directly from `IosGameActivity.kt` via JNI.
//! Uses `super::android` (`call_activity`, `call_activity_on`, `current_java_activity`, `window_size`) and
//! `crate::apple::screens::{focus, pointer, scene_windows, spoken, touch}`.
//!
//! Main parts, in order: `install_callbacks`, JNI inputs from Android (`nativeFocusKey`,
//! `nativeAccessibility`, `nativeMouse`), and outbound calls to `IosGameActivity`.

use jni_sys::{jfloat, jint, jobject, jvalue, JNIEnv};

use super::android::{call_activity, call_activity_on, current_java_activity, window_size};
use crate::apple::screens::{focus, pointer, scene_windows, spoken, touch};

/// Registers the Android callbacks for pointer icons, screen orientation, and accessibility speech.
pub(super) fn install_callbacks() {
    pointer::set_pointer_screen(show_pointer);
    scene_windows::set_turn_screen(turn_screen);
    spoken::set_announcer(announce);
}

/// Receives a key the focus system may use (`screens::focus::key` says which numbers mean what).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeFocusKey(
    _environment: *mut JNIEnv,
    _activity: jobject,
    key: jint,
) {
    focus::key(key);
}

/// Receives the phone's accessibility switches as `screens::spoken` numbers them.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAccessibility(
    _environment: *mut JNIEnv,
    _activity: jobject,
    switches: jint,
) {
    spoken::set_device_settings(switches as u32);
}

/// Receives a mouse hovering, leaving or using its button, in window pixels.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeMouse(
    _environment: *mut JNIEnv,
    _activity: jobject,
    phase: jint,
    x: jfloat,
    y: jfloat,
    modifiers: jint,
) {
    let what = match phase {
        0 => pointer::Mouse::Hover,
        2 => pointer::Mouse::Down,
        3 => pointer::Mouse::Drag,
        4 => pointer::Mouse::Up,
        _ => pointer::Mouse::Gone,
    };
    let (width, height) = window_size();
    let point = touch::window_to_points(f64::from(x), f64::from(y), width, height);
    pointer::mouse(what, point, modifiers.max(0) as usize);
}

/// Changes the Android mouse pointer's icon as the game's pointer style asks.
fn show_pointer(icon: i32) {
    unsafe {
        call_activity(c"pointerLooks", c"(I)V", &[jvalue { i: icon }]);
    }
}

/// Turns the phone's screen for a program that asked to face another way.
fn turn_screen(orientation: i32) {
    unsafe {
        call_activity(c"turnScreen", c"(I)V", &[jvalue { i: orientation }]);
    }
}

/// Has the phone's screen reader say something.
fn announce(words: &str) {
    let units: Vec<u16> = words.encode_utf16().collect();
    unsafe {
        let Some(java) = current_java_activity() else {
            return;
        };
        let environment = java.environment;
        let functions = &**environment;
        let text = (functions.NewString.unwrap())(environment, units.as_ptr(), units.len() as jint);
        call_activity_on(&java, c"announce", c"(Ljava/lang/String;)V", &[jvalue { l: text }]);
        (functions.DeleteLocalRef.unwrap())(environment, text);
    }
}

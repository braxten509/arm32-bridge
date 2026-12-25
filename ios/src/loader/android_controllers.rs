//! Android JNI entry points for game controllers and vibration.
//!
//! Used by `IosGameActivity` in the phone app (`IosControllers.kt`, `IosVibration.kt`): it tells
//! of controllers and their buttons, and is told what the phone or a controller should do to be
//! felt.
//!
//! Uses `super::android` (calls into the activity, Java texts),
//! `crate::apple::services::{game_controller::phone_input, haptics::output}`, and `jni_sys`.
//!
//! Main parts, in order: controllers joining, leaving and moving, then vibration.

use std::sync::Arc;

use jni_sys::*;

use super::android::{call_activity, java_string};
use crate::apple::services::game_controller::phone_input::{self, ControllerState};
use crate::apple::services::haptics::output::{self, Feeling};

/// Sticks (left, right), direction pad, and triggers, as `IosControllers.kt` sends them.
const AXIS_COUNT: usize = 8;
const MILLISECONDS: f64 = 1000.0;

/// A game controller is there (at the start of the game, or just now).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeControllerJoined(
    environment: *mut JNIEnv,
    _activity: jobject,
    device: jint,
    name: jstring,
    vendor: jint,
    product: jint,
    vibrates: jboolean,
) {
    let name = java_string(environment, name);
    phone_input::controller_joined(device, name, vendor, product, vibrates != JNI_FALSE);
}

/// A game controller is gone.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeControllerLeft(
    _environment: *mut JNIEnv,
    _activity: jobject,
    device: jint,
) {
    phone_input::controller_left(device);
}

/// Something moved on a game controller: all its axes and buttons as they are now.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeControllerMoved(
    environment: *mut JNIEnv,
    _activity: jobject,
    device: jint,
    axes: jfloatArray,
    buttons: jint,
) {
    let functions = &**environment;
    if axes.is_null() || (functions.GetArrayLength.unwrap())(environment, axes) < AXIS_COUNT as jsize {
        return;
    }
    let mut values = [0f32; AXIS_COUNT];
    (functions.GetFloatArrayRegion.unwrap())(environment, axes, 0, AXIS_COUNT as jsize, values.as_mut_ptr());
    let [left_x, left_y, right_x, right_y, pad_x, pad_y, left_trigger, right_trigger] = values;
    phone_input::controller_moved(
        device,
        ControllerState {
            left_stick: (left_x, left_y),
            right_stick: (right_x, right_y),
            direction_pad: (pad_x, pad_y),
            left_trigger,
            right_trigger,
            buttons: buttons as u32,
        },
    );
}

/// Says whether the phone itself can vibrate (a controller may anyway); told before the game starts.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetVibrates(
    _environment: *mut JNIEnv,
    _activity: jobject,
    vibrates: jboolean,
) {
    output::set_haptic_sink(Some(Arc::new(feel)), vibrates != JNI_FALSE);
}

/// Makes the phone or a controller felt: `IosGameActivity.feel`.
fn feel(feeling: Feeling) {
    let (tap, tap_sharpness) = feeling
        .tap
        .map_or((0.0, 0.0), |touch| (touch.intensity, touch.sharpness));
    let (buzz, milliseconds) = feeling.buzz.map_or((0.0, 0), |(touch, seconds)| {
        (
            touch.intensity,
            (seconds * MILLISECONDS).min(f64::from(i32::MAX)) as jint,
        )
    });
    unsafe {
        call_activity(
            c"feel",
            c"(IFFFI)V",
            &[
                jvalue { i: feeling.device },
                jvalue { f: tap },
                jvalue { f: tap_sharpness },
                jvalue { f: buzz },
                jvalue { i: milliseconds },
            ],
        );
    }
}

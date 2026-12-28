//! `UIAccelerometer`, `UIAcceleration`, and shake-gesture delivery for UIKit apps.
//!
//! Used by `views::mod` (`register`, `deliver_accelerometer_sample`, and `cancel_shake_for_pause`),
//! `services::system::motion` (forwarding live Android accelerometer samples on the main thread),
//! and motion unit tests.
//!
//! Uses `super::responder`, `crate::apple::core_data::string`, `crate::apple::screens::touch`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: throttling/shake constants, `AccelerationState` and `ShakeState` types,
//! shared statics, `register` and delivery helpers, private helpers, and Objective-C methods.

use std::sync::{Mutex, OnceLock};

use super::responder::deliver_motion_event;
use crate::apple::core_data::string;
use crate::apple::screens::touch;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ACCELEROMETER_INSTANCE_SIZE: usize = 8;
const ACCELERATION_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
/// Default `UIAccelerometer` delivery period (~60 Hz) when `updateInterval` is unset or non-positive.
const DEFAULT_UPDATE_INTERVAL: f64 = 1.0 / 60.0;
/// Shortest allowed `UIAccelerometer` delivery period (100 Hz), matching UIKit's hardware cap.
const MINIMUM_UPDATE_INTERVAL: f64 = 1.0 / 100.0;
/// User-acceleration spike magnitude (in g) that starts a UIKit shake gesture.
const SHAKE_START_THRESHOLD: f64 = 2.0;
/// User-acceleration magnitude (in g) below which a shake gesture is considered quiet.
const SHAKE_QUIET_THRESHOLD: f64 = 1.2;
/// Quiet duration in seconds after a shake spike before `motionEnded:withEvent:` fires.
const SHAKE_END_QUIET_SECONDS: f64 = 0.35;
/// `UIEventSubtypeMotionShake`.
const MOTION_SUBTYPE_SHAKE: isize = 1;
const DEFAULT_RETAIN_COUNT: usize = 1;

#[derive(Clone, Copy)]
struct AccelerationState {
    x: f64,
    y: f64,
    z: f64,
    timestamp: f64,
}

#[derive(Default)]
struct ShakeState {
    shaking: bool,
    last_spike_timestamp: f64,
}

static SHARED_ACCELEROMETER: OnceLock<Id> = OnceLock::new();
static ACCELERATION_CLASS: OnceLock<Class> = OnceLock::new();
/// Leaked zeroing weak-reference slot (`Box<Id>`) holding `UIAccelerometer.delegate`.
static DELEGATE_WEAK_SLOT: OnceLock<usize> = OnceLock::new();
static LAST_DELIVERED_TIMESTAMP: Mutex<Option<f64>> = Mutex::new(None);
static SHAKE_STATE: Mutex<ShakeState> = Mutex::new(ShakeState {
    shaking: false,
    last_spike_timestamp: 0.0,
});

/// Registers `UIAccelerometer` and the reference-counted `UIAcceleration` class.
pub(super) fn register() {
    let accelerometer = define_class("UIAccelerometer", "NSObject", ACCELEROMETER_INSTANCE_SIZE);
    class_methods(accelerometer, &[("sharedAccelerometer", accelerometer_shared as usize)]);
    methods(
        accelerometer,
        &[
            ("delegate", accelerometer_delegate as usize),
            ("setDelegate:", accelerometer_set_delegate as usize),
            ("updateInterval", accelerometer_interval as usize),
            ("setUpdateInterval:", accelerometer_set_interval as usize),
        ],
    );

    let acceleration = define_class("UIAcceleration", "NSObject", ACCELERATION_INSTANCE_SIZE);
    counted::count_class(acceleration);
    let _ = ACCELERATION_CLASS.set(acceleration);
    class_methods(
        acceleration,
        &[
            ("alloc", acceleration_alloc as usize),
            ("allocWithZone:", acceleration_alloc_with_zone as usize),
        ],
    );
    methods(
        acceleration,
        &[
            ("retain", acceleration_retain as usize),
            ("release", acceleration_release as usize),
            ("autorelease", acceleration_autorelease as usize),
            ("retainCount", acceleration_retain_count as usize),
            ("dealloc", acceleration_dealloc as usize),
            ("timestamp", acceleration_timestamp as usize),
            ("x", acceleration_x as usize),
            ("y", acceleration_y as usize),
            ("z", acceleration_z as usize),
            ("description", acceleration_description as usize),
        ],
    );
}

/// Delivers one accelerometer sample on the main thread to `UIAccelerometer.delegate` and shake listeners.
///
/// Allocates a fresh autoreleased `UIAcceleration` per delivery so delegates that retain the
/// previous sample (such as for shake deltas) observe distinct immutable readings.
pub(crate) fn deliver_sample(
    x: f64,
    y: f64,
    z: f64,
    timestamp: f64,
    shake_peak_magnitude: f64,
    shake_peak_timestamp: f64,
) {
    update_shake_gesture(shake_peak_magnitude, shake_peak_timestamp);

    let Some(&shared) = SHARED_ACCELEROMETER.get() else {
        return;
    };
    let delegate = counted::load_weak_retained(delegate_slot());
    if delegate == 0 {
        return;
    }

    let configured_interval = property_get(shared, "updateInterval")
        .map(f64::from_bits)
        .unwrap_or(0.0);
    let effective_interval = if configured_interval <= 0.0 {
        DEFAULT_UPDATE_INTERVAL
    } else {
        configured_interval.max(MINIMUM_UPDATE_INTERVAL)
    };
    let should_deliver = {
        let mut last = LAST_DELIVERED_TIMESTAMP
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let throttled = last.is_some_and(|previous| timestamp >= previous && timestamp - previous < effective_interval);
        if !throttled {
            *last = Some(timestamp);
        }
        !throttled
    };

    if should_deliver && runtime::responds(delegate, "accelerometer:didAccelerate:") {
        let sample = make_acceleration(x, y, z, timestamp);
        counted::autorelease(sample);
        runtime::send(delegate, "accelerometer:didAccelerate:", &[shared, sample]);
    }
    counted::release(delegate);
}

/// Resets throttling and cancels any in-progress shake gesture when the game moves to the background.
pub(crate) fn cancel_shake_for_pause() {
    *LAST_DELIVERED_TIMESTAMP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    let was_shaking = {
        let mut state = SHAKE_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = state.shaking;
        state.shaking = false;
        state.last_spike_timestamp = 0.0;
        previous
    };
    if was_shaking {
        let event = touch::make_motion_event(0.0, MOTION_SUBTYPE_SHAKE);
        deliver_motion_event("motionCancelled:withEvent:", MOTION_SUBTYPE_SHAKE, event);
    }
}

/// Resets throttling, delegate, and shake state between unit tests.
#[cfg(feature = "own_tests")]
pub(crate) fn reset_for_tests() {
    *LAST_DELIVERED_TIMESTAMP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    *SHAKE_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = ShakeState::default();
    counted::store_weak(delegate_slot(), 0);
    if let Some(&shared) = SHARED_ACCELEROMETER.get() {
        crate::apple::shared::properties::property_set(shared, "updateInterval", 0.0_f64.to_bits());
    }
}

fn delegate_slot() -> *mut Id {
    let address = *DELEGATE_WEAK_SLOT.get_or_init(|| Box::into_raw(Box::new(0usize)) as usize);
    address as *mut Id
}

/// Tracks high-pass acceleration peaks to fire `motionBegan:withEvent:` and `motionEnded:withEvent:`.
fn update_shake_gesture(user_acceleration_magnitude: f64, timestamp: f64) {
    let selector = {
        let mut state = SHAKE_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.shaking {
            if user_acceleration_magnitude >= SHAKE_START_THRESHOLD {
                state.shaking = true;
                state.last_spike_timestamp = timestamp;
                Some("motionBegan:withEvent:")
            } else {
                None
            }
        } else if user_acceleration_magnitude >= SHAKE_QUIET_THRESHOLD {
            state.last_spike_timestamp = timestamp;
            None
        } else if timestamp < state.last_spike_timestamp
            || timestamp - state.last_spike_timestamp >= SHAKE_END_QUIET_SECONDS
        {
            state.shaking = false;
            Some("motionEnded:withEvent:")
        } else {
            None
        }
    };
    if let Some(selector) = selector {
        let event = touch::make_motion_event(timestamp, MOTION_SUBTYPE_SHAKE);
        deliver_motion_event(selector, MOTION_SUBTYPE_SHAKE, event);
    }
}

fn make_acceleration(x: f64, y: f64, z: f64, timestamp: f64) -> Id {
    let class = *ACCELERATION_CLASS
        .get()
        .expect("UIAcceleration must be registered before delivering samples");
    let object = alloc_acceleration(class);
    let payload = Box::into_raw(Box::new(AccelerationState { x, y, z, timestamp })) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = payload };
    object
}

fn alloc_acceleration(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    if ACCELERATION_CLASS.get().copied() == Some(class) {
        counted::track(object, clean_up_acceleration);
    }
    object
}

fn clean_up_acceleration(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut AccelerationState;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        unsafe { drop(Box::from_raw(pointer)) };
    }
    runtime::object_finished(object);
}

fn acceleration_state(object: Id) -> AccelerationState {
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const AccelerationState) };
    if pointer.is_null() {
        AccelerationState {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            timestamp: 0.0,
        }
    } else {
        unsafe { *pointer }
    }
}

extern "C" fn accelerometer_shared(_class: Class, _selector: Sel) -> Id {
    *SHARED_ACCELEROMETER.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIAccelerometer")))
}

extern "C" fn accelerometer_delegate(_this: Id, _selector: Sel) -> Id {
    let delegate = counted::load_weak_retained(delegate_slot());
    if delegate != 0 {
        counted::release(delegate);
    }
    delegate
}

extern "C" fn accelerometer_set_delegate(_this: Id, _selector: Sel, delegate: Id) {
    counted::store_weak(delegate_slot(), delegate);
    *LAST_DELIVERED_TIMESTAMP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

define_property!(
    accelerometer_interval,
    accelerometer_set_interval,
    "updateInterval",
    f64,
    0.0
);

extern "C" fn acceleration_alloc(class: Class, _selector: Sel) -> Id {
    alloc_acceleration(class)
}

extern "C" fn acceleration_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_acceleration(class)
}

extern "C" fn acceleration_retain(this: Id, _selector: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn acceleration_release(this: Id, _selector: Sel) {
    counted::root_release(this);
}

extern "C" fn acceleration_autorelease(this: Id, _selector: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn acceleration_retain_count(this: Id, _selector: Sel) -> usize {
    counted::count(this).unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn acceleration_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        clean_up_acceleration(this);
    }
}

extern "C" fn acceleration_timestamp(this: Id, _selector: Sel) -> f64 {
    acceleration_state(this).timestamp
}

extern "C" fn acceleration_x(this: Id, _selector: Sel) -> f64 {
    acceleration_state(this).x
}

extern "C" fn acceleration_y(this: Id, _selector: Sel) -> f64 {
    acceleration_state(this).y
}

extern "C" fn acceleration_z(this: Id, _selector: Sel) -> f64 {
    acceleration_state(this).z
}

extern "C" fn acceleration_description(this: Id, _selector: Sel) -> Id {
    let state = acceleration_state(this);
    string::make(&format!(
        "<UIAcceleration: {this:#x} x={:.4} y={:.4} z={:.4} timestamp={:.4}>",
        state.x, state.y, state.z, state.timestamp
    ))
}

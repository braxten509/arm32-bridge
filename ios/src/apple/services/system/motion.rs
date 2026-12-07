//! CoreMotion `CMMotionManager` stand-in reporting no motion sensors available.
//!
//! Used by `super::register`. Answers availability/active queries with `NO`, data accessors
//! with `nil`, and logs once when a game starts updates.
//!
//! Uses `crate::apple::shared::{object, stubs}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and `CMMotionManager` start-update logging methods.

use std::sync::Once;

use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const MOTION_ERROR_DOMAIN: &str = "CMErrorDomain";

/// Registers `CMErrorDomain` and `CMMotionManager` with its availability, data, interval, and start/stop methods.
pub(super) fn register(registry: &mut Registry) {
    registry.data(MOTION_ERROR_DOMAIN, leak(string::make(MOTION_ERROR_DOMAIN)));
    let motion = define_class("CMMotionManager", "NSObject", 8);
    let mut list: Vec<(&str, usize)> = vec![
        ("isDeviceMotionAvailable", stubs::return_false as usize),
        ("isAccelerometerAvailable", stubs::return_false as usize),
        ("isGyroAvailable", stubs::return_false as usize),
        ("isMagnetometerAvailable", stubs::return_false as usize),
        ("isDeviceMotionActive", stubs::return_false as usize),
        ("isAccelerometerActive", stubs::return_false as usize),
        ("isGyroActive", stubs::return_false as usize),
        ("isMagnetometerActive", stubs::return_false as usize),
        ("deviceMotion", stubs::return_nil as usize),
        ("accelerometerData", stubs::return_nil as usize),
        ("gyroData", stubs::return_nil as usize),
        ("magnetometerData", stubs::return_nil as usize),
        ("setDeviceMotionUpdateInterval:", stubs::ignore_double as usize),
        ("setAccelerometerUpdateInterval:", stubs::ignore_double as usize),
        ("setGyroUpdateInterval:", stubs::ignore_double as usize),
        ("setMagnetometerUpdateInterval:", stubs::ignore_double as usize),
        (
            "startDeviceMotionUpdatesToQueue:withHandler:",
            motion_start_with_handler as usize,
        ),
        (
            "startAccelerometerUpdatesToQueue:withHandler:",
            motion_start_with_handler as usize,
        ),
        (
            "startGyroUpdatesToQueue:withHandler:",
            motion_start_with_handler as usize,
        ),
        (
            "startDeviceMotionUpdatesUsingReferenceFrame:",
            motion_start_with_frame as usize,
        ),
        (
            "startDeviceMotionUpdatesUsingReferenceFrame:toQueue:withHandler:",
            motion_start_with_frame_handler as usize,
        ),
    ];
    for name in [
        "startDeviceMotionUpdates",
        "startAccelerometerUpdates",
        "startGyroUpdates",
        "startMagnetometerUpdates",
    ] {
        list.push((name, motion_start as usize));
    }
    for name in [
        "stopDeviceMotionUpdates",
        "stopAccelerometerUpdates",
        "stopGyroUpdates",
        "stopMagnetometerUpdates",
    ] {
        list.push((name, stubs::return_nothing as usize));
    }
    methods(motion, &list);
}

extern "C" fn motion_start(_this: Id, selector: Sel) {
    static ONCE: Once = Once::new();
    let name = runtime::lock().sel_name(selector);
    ONCE.call_once(|| {
        crate::log!("motion: -[CMMotionManager {name}]: no motion sensors offered yet; the game is told none are there")
    });
}

extern "C" fn motion_start_with_handler(this: Id, selector: Sel, _queue: Id, _handler: Id) {
    motion_start(this, selector);
}

extern "C" fn motion_start_with_frame(this: Id, selector: Sel, _frame: usize) {
    motion_start(this, selector);
}

extern "C" fn motion_start_with_frame_handler(this: Id, selector: Sel, _frame: usize, _queue: Id, _handler: Id) {
    motion_start(this, selector);
}

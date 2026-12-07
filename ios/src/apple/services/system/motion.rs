//! CoreMotion `CMMotionManager` and motion sample data stand-ins.
//!
//! Used by `super::register`. Answers availability and active queries with `NO`, stores update
//! intervals and display flags, returns `nil` for live sensor samples, exposes zero/identity value
//! classes (`CMLogItem`, `CMAccelerometerData`, `CMGyroData`, `CMMagnetometerData`, `CMAttitude`,
//! `CMDeviceMotion`), and logs once when a game starts updates.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error constant and C-layout sample types, `register`, interval/display
//! properties, start-update logging methods, and sample value getters.

use std::sync::Once;

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const MOTION_ERROR_DOMAIN: &str = "CMErrorDomain";

#[repr(C)]
#[derive(Clone, Copy)]
struct Triple {
    x: f64,
    y: f64,
    z: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Quaternion {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RotationMatrix {
    entries: [f64; 9],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CalibratedMagneticField {
    field: Triple,
    accuracy: i32,
}

/// Registers `CMErrorDomain`, `CMMotionManager`, and the CoreMotion sample data classes.
pub(super) fn register(registry: &mut Registry) {
    registry.data(MOTION_ERROR_DOMAIN, leak(string::make(MOTION_ERROR_DOMAIN)));
    register_sample_classes();
    let motion = define_class("CMMotionManager", "NSObject", 8);
    class_methods(motion, &[("availableAttitudeReferenceFrames", class_zero as usize)]);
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
        ("deviceMotionUpdateInterval", device_motion_interval as usize),
        ("setDeviceMotionUpdateInterval:", set_device_motion_interval as usize),
        ("accelerometerUpdateInterval", accelerometer_interval as usize),
        ("setAccelerometerUpdateInterval:", set_accelerometer_interval as usize),
        ("gyroUpdateInterval", gyro_interval as usize),
        ("setGyroUpdateInterval:", set_gyro_interval as usize),
        ("magnetometerUpdateInterval", magnetometer_interval as usize),
        ("setMagnetometerUpdateInterval:", set_magnetometer_interval as usize),
        ("attitudeReferenceFrame", instance_zero as usize),
        ("availableAttitudeReferenceFrames", instance_zero as usize),
        ("showsDeviceMovementDisplay", shows_movement_display as usize),
        ("setShowsDeviceMovementDisplay:", set_shows_movement_display as usize),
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
            "startMagnetometerUpdatesToQueue:withHandler:",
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

fn register_sample_classes() {
    let log_item = define_class("CMLogItem", "NSObject", 8);
    methods(log_item, &[("timestamp", zero_double as usize)]);

    let accelerometer = define_class("CMAccelerometerData", "CMLogItem", 8);
    methods(accelerometer, &[("acceleration", zero_triple as usize)]);

    let gyro = define_class("CMGyroData", "CMLogItem", 8);
    methods(gyro, &[("rotationRate", zero_triple as usize)]);

    let magnetometer = define_class("CMMagnetometerData", "CMLogItem", 8);
    methods(magnetometer, &[("magneticField", zero_triple as usize)]);

    let attitude = define_class("CMAttitude", "NSObject", 8);
    methods(
        attitude,
        &[
            ("roll", zero_double as usize),
            ("pitch", zero_double as usize),
            ("yaw", zero_double as usize),
            ("quaternion", identity_quaternion as usize),
            ("rotationMatrix", identity_rotation as usize),
            ("multiplyByInverseOfAttitude:", stubs::ignore_object as usize),
        ],
    );

    let device_motion = define_class("CMDeviceMotion", "CMLogItem", 8);
    methods(
        device_motion,
        &[
            ("attitude", stubs::return_nil as usize),
            ("rotationRate", zero_triple as usize),
            ("gravity", zero_triple as usize),
            ("userAcceleration", zero_triple as usize),
            ("magneticField", zero_calibrated_field as usize),
        ],
    );
}

define_property!(
    device_motion_interval,
    set_device_motion_interval,
    "deviceMotionUpdateInterval",
    f64,
    0.0
);
define_property!(
    accelerometer_interval,
    set_accelerometer_interval,
    "accelerometerUpdateInterval",
    f64,
    0.0
);
define_property!(gyro_interval, set_gyro_interval, "gyroUpdateInterval", f64, 0.0);
define_property!(
    magnetometer_interval,
    set_magnetometer_interval,
    "magnetometerUpdateInterval",
    f64,
    0.0
);
define_property!(
    shows_movement_display,
    set_shows_movement_display,
    "showsDeviceMovementDisplay",
    bool,
    false
);

extern "C" fn class_zero(_: Class, _: Sel) -> usize {
    0
}

extern "C" fn instance_zero(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn zero_double(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn zero_triple(_: Id, _: Sel) -> Triple {
    Triple { x: 0.0, y: 0.0, z: 0.0 }
}

extern "C" fn identity_quaternion(_: Id, _: Sel) -> Quaternion {
    Quaternion {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    }
}

extern "C" fn identity_rotation(_: Id, _: Sel) -> RotationMatrix {
    RotationMatrix {
        entries: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    }
}

extern "C" fn zero_calibrated_field(_: Id, _: Sel) -> CalibratedMagneticField {
    CalibratedMagneticField {
        field: Triple { x: 0.0, y: 0.0, z: 0.0 },
        accuracy: -1,
    }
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

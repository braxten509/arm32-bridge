//! Unit tests for `UIAccelerometer`, `CMMotionManager`, `CMAttitude`, `UIDevice`, and shakes.
//!
//! Used by `cargo test` via `super`. Uses `super`, `super::attitude`,
//! `crate::apple::core_data::{run_loop, string}`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and `crate::loader::run`.
//!
//! Main parts, in order: shared test lock and constants, mock Objective-C classes and test blocks,
//! typed Objective-C return helpers, and test cases.

use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::attitude::{CalibratedMagneticField, Quaternion, RotationMatrix, Triple};
use super::{
    deliver_accelerometer, deliver_attitude, deliver_gyroscope, deliver_magnetometer, reset_for_tests,
    set_hardware_availability,
};
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::run;

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
const EPSILON: f64 = 1e-4;
const HALF_PI: f64 = std::f64::consts::FRAC_PI_2;
const QUARTER_TURN_COMPONENT: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Serializes motion tests because they share the process-wide `UIAccelerometer`, `UIDevice`, and `MotionHub`.
static MOTION_TEST_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct RecordedAccelerometer {
    samples: Vec<(Id, f64, f64, f64, f64)>,
    retained_last: Id,
}

static RECORDED_ACCELEROMETER: Mutex<RecordedAccelerometer> = Mutex::new(RecordedAccelerometer {
    samples: Vec::new(),
    retained_last: 0,
});
static ORIENTATION_NOTIFICATIONS: AtomicUsize = AtomicUsize::new(0);
static LAST_NOTIFIED_ORIENTATION: AtomicIsize = AtomicIsize::new(0);
static SHAKE_BEGAN_COUNT: AtomicUsize = AtomicUsize::new(0);
static SHAKE_ENDED_COUNT: AtomicUsize = AtomicUsize::new(0);
static LAST_MOTION_EVENT_TYPE: AtomicIsize = AtomicIsize::new(-1);
static LAST_MOTION_EVENT_SUBTYPE: AtomicIsize = AtomicIsize::new(-1);

#[repr(C)]
struct TestMotionBlock {
    header: BlockHeader,
    hits: AtomicUsize,
    last_x_bits: AtomicUsize,
    last_y_bits: AtomicUsize,
    last_z_bits: AtomicUsize,
    last_error: AtomicUsize,
}

fn setup_motion_test() -> std::sync::MutexGuard<'static, ()> {
    let guard = MOTION_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let delegate = define_class("MotionTestAccelerometerDelegate", "NSObject", 8);
        methods(
            delegate,
            &[("accelerometer:didAccelerate:", test_did_accelerate as usize)],
        );
        let observer = define_class("MotionTestOrientationObserver", "NSObject", 8);
        methods(observer, &[("onOrientation:", test_orientation_changed as usize)]);
        let responder = define_class("MotionTestShakeController", "UIViewController", 16);
        methods(
            responder,
            &[
                ("motionBegan:withEvent:", test_motion_began as usize),
                ("motionEnded:withEvent:", test_motion_ended as usize),
            ],
        );
    });
    reset_for_tests();
    let mut recorded = RECORDED_ACCELEROMETER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if recorded.retained_last != 0 {
        counted::release(recorded.retained_last);
        recorded.retained_last = 0;
    }
    recorded.samples.clear();
    ORIENTATION_NOTIFICATIONS.store(0, Ordering::SeqCst);
    LAST_NOTIFIED_ORIENTATION.store(0, Ordering::SeqCst);
    SHAKE_BEGAN_COUNT.store(0, Ordering::SeqCst);
    SHAKE_ENDED_COUNT.store(0, Ordering::SeqCst);
    LAST_MOTION_EVENT_TYPE.store(-1, Ordering::SeqCst);
    LAST_MOTION_EVENT_SUBTYPE.store(-1, Ordering::SeqCst);
    guard
}

fn send_f64(object: Id, selector_name: &str) -> f64 {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel) -> f64 =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector)
}

fn send_set_f64(object: Id, selector_name: &str, value: f64) {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel, f64) =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector, value);
}

fn send_triple(object: Id, selector_name: &str) -> Triple {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel) -> Triple =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector)
}

fn send_quaternion(object: Id, selector_name: &str) -> Quaternion {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel) -> Quaternion =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector)
}

fn send_rotation_matrix(object: Id, selector_name: &str) -> RotationMatrix {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel) -> RotationMatrix =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector)
}

fn send_calibrated_field(object: Id, selector_name: &str) -> CalibratedMagneticField {
    let selector = runtime::sel(selector_name);
    let function: extern "C" fn(Id, Sel) -> CalibratedMagneticField =
        unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(selector_name)) };
    function(object, selector)
}

extern "C" fn test_did_accelerate(_this: Id, _selector: Sel, _accelerometer: Id, acceleration: Id) {
    let x = send_f64(acceleration, "x");
    let y = send_f64(acceleration, "y");
    let z = send_f64(acceleration, "z");
    let timestamp = send_f64(acceleration, "timestamp");
    let mut recorded = RECORDED_ACCELEROMETER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Retain the first acceleration (like 100 Doors's self.lastAcceleration) so we can verify
    // subsequent deliveries create distinct objects without mutating retained ones.
    if recorded.retained_last == 0 {
        recorded.retained_last = counted::retain(acceleration);
    }
    recorded.samples.push((acceleration, x, y, z, timestamp));
}

extern "C" fn test_orientation_changed(_this: Id, _selector: Sel, notification: Id) {
    ORIENTATION_NOTIFICATIONS.fetch_add(1, Ordering::SeqCst);
    let device = runtime::send(notification, "object", &[]);
    let orientation = runtime::send(device, "orientation", &[]) as isize;
    LAST_NOTIFIED_ORIENTATION.store(orientation, Ordering::SeqCst);
}

extern "C" fn test_motion_began(_this: Id, _selector: Sel, _subtype: isize, event: Id) {
    SHAKE_BEGAN_COUNT.fetch_add(1, Ordering::SeqCst);
    LAST_MOTION_EVENT_TYPE.store(runtime::send(event, "type", &[]) as isize, Ordering::SeqCst);
    LAST_MOTION_EVENT_SUBTYPE.store(runtime::send(event, "subtype", &[]) as isize, Ordering::SeqCst);
}

extern "C" fn test_motion_ended(_this: Id, _selector: Sel, _subtype: isize, event: Id) {
    SHAKE_ENDED_COUNT.fetch_add(1, Ordering::SeqCst);
    LAST_MOTION_EVENT_TYPE.store(runtime::send(event, "type", &[]) as isize, Ordering::SeqCst);
    LAST_MOTION_EVENT_SUBTYPE.store(runtime::send(event, "subtype", &[]) as isize, Ordering::SeqCst);
}

extern "C" fn test_accelerometer_block_invoke(block_address: usize, sample: Id, error: Id) {
    let block = unsafe { &*(block_address as *const TestMotionBlock) };
    let vector = send_triple(sample, "acceleration");
    block.last_x_bits.store(vector.x.to_bits() as usize, Ordering::SeqCst);
    block.last_y_bits.store(vector.y.to_bits() as usize, Ordering::SeqCst);
    block.last_z_bits.store(vector.z.to_bits() as usize, Ordering::SeqCst);
    block.last_error.store(error, Ordering::SeqCst);
    block.hits.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn test_gyroscope_block_invoke(block_address: usize, sample: Id, error: Id) {
    let block = unsafe { &*(block_address as *const TestMotionBlock) };
    let vector = send_triple(sample, "rotationRate");
    block.last_x_bits.store(vector.x.to_bits() as usize, Ordering::SeqCst);
    block.last_y_bits.store(vector.y.to_bits() as usize, Ordering::SeqCst);
    block.last_z_bits.store(vector.z.to_bits() as usize, Ordering::SeqCst);
    block.last_error.store(error, Ordering::SeqCst);
    block.hits.fetch_add(1, Ordering::SeqCst);
}

fn make_test_block(invoke: extern "C" fn(usize, Id, Id)) -> Box<TestMotionBlock> {
    Box::new(TestMotionBlock {
        header: BlockHeader {
            isa: 0,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: invoke as usize,
            descriptor: std::ptr::null(),
        },
        hits: AtomicUsize::new(0),
        last_x_bits: AtomicUsize::new(0),
        last_y_bits: AtomicUsize::new(0),
        last_z_bits: AtomicUsize::new(0),
        last_error: AtomicUsize::new(usize::MAX),
    })
}

#[test]
fn ui_accelerometer_delivers_distinct_samples_respects_interval_and_cleans_up() {
    let _guard = setup_motion_test();
    run_loop::as_main(|| {
        let accelerometer = runtime::send(runtime::class_named("UIAccelerometer"), "sharedAccelerometer", &[]);
        let delegate = runtime::alloc_instance(runtime::class_named("MotionTestAccelerometerDelegate"));
        send_set_f64(accelerometer, "setUpdateInterval:", 0.05);
        assert!((send_f64(accelerometer, "updateInterval") - 0.05).abs() < EPSILON);
        runtime::send(accelerometer, "setDelegate:", &[delegate]);
        assert_eq!(runtime::send(accelerometer, "delegate", &[]), delegate);

        // Upright sample (iOS portrait: y = -1.0).
        deliver_accelerometer(0.0, -1.0, 0.0, 10.00);
        run_loop::run_main_loop_briefly();

        // Sample within 0.05 s interval is throttled.
        deliver_accelerometer(0.25, 0.5, 0.0, 10.02);
        run_loop::run_main_loop_briefly();

        // Upside-down sample after 0.05 s interval delivers as a distinct UIAcceleration instance.
        deliver_accelerometer(0.0, 1.0, 0.0, 10.06);
        run_loop::run_main_loop_briefly();

        // Clearing delegate stops further delivery.
        runtime::send(accelerometer, "setDelegate:", &[0]);
        deliver_accelerometer(1.0, 0.0, 0.0, 10.20);
        run_loop::run_main_loop_briefly();

        let (first_id, second_id, retained_last) = {
            let recorded = RECORDED_ACCELEROMETER.lock().unwrap();
            assert_eq!(recorded.samples.len(), 2);
            assert!((recorded.samples[0].2 - (-1.0)).abs() < EPSILON);
            assert!((recorded.samples[1].2 - 1.0).abs() < EPSILON);
            assert_ne!(recorded.samples[0].0, recorded.samples[1].0);
            (recorded.samples[0].0, recorded.samples[1].0, recorded.retained_last)
        };
        // Retained first sample keeps its original upright value; unretained second sample was cleaned up.
        assert_eq!(retained_last, first_id);
        assert!(counted::is_tracked(first_id));
        assert!((send_f64(first_id, "y") - (-1.0)).abs() < EPSILON);
        assert!(!counted::is_tracked(second_id));
    });
}

#[test]
fn motion_manager_pull_updates_cover_all_four_sensors_and_attitude_math() {
    let _guard = setup_motion_test();
    run_loop::as_main(|| {
        set_hardware_availability(true, true, true, true);
        let manager_class = runtime::class_named("CMMotionManager");
        assert_eq!(
            runtime::send(manager_class, "availableAttitudeReferenceFrames", &[]),
            0b1111
        );

        let manager = runtime::send(runtime::send(manager_class, "alloc", &[]), "init", &[]);
        assert_eq!(runtime::send(manager, "isAccelerometerAvailable", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isGyroAvailable", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isMagnetometerAvailable", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isDeviceMotionAvailable", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "accelerometerData", &[]), 0);
        assert_eq!(runtime::send(manager, "deviceMotion", &[]), 0);

        runtime::send(manager, "startAccelerometerUpdates", &[]);
        runtime::send(manager, "startGyroUpdates", &[]);
        runtime::send(manager, "startMagnetometerUpdates", &[]);
        runtime::send(manager, "startDeviceMotionUpdatesUsingReferenceFrame:", &[4]);
        assert_eq!(runtime::send(manager, "isAccelerometerActive", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isGyroActive", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isMagnetometerActive", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "isDeviceMotionActive", &[]) & 0xFF, 1);
        assert_eq!(runtime::send(manager, "attitudeReferenceFrame", &[]), 4);

        // Upright portrait: +90 degrees pitch around +X -> gravity = (0, -1, 0).
        // Add +0.5 g user acceleration along +X on top of upright gravity.
        deliver_attitude(QUARTER_TURN_COMPONENT, 0.0, 0.0, QUARTER_TURN_COMPONENT, 20.0);
        deliver_accelerometer(0.5, -1.0, 0.0, 20.0);
        deliver_gyroscope(0.1, -0.2, 0.3, 20.0);
        deliver_magnetometer(12.0, -34.0, 56.0, 2, 20.0);

        let pool = counted::pool_push();
        let acceleration_sample = runtime::send(manager, "accelerometerData", &[]);
        assert_ne!(acceleration_sample, 0);
        assert_eq!(
            runtime::send(manager, "accelerometerData", &[]),
            acceleration_sample,
            "unchanged sequence reuses the cached sample object"
        );
        let acceleration = send_triple(acceleration_sample, "acceleration");
        assert!((acceleration.x - 0.5).abs() < EPSILON);
        assert!((acceleration.y - (-1.0)).abs() < EPSILON);
        assert!((send_f64(acceleration_sample, "timestamp") - 20.0).abs() < EPSILON);

        let gyro_sample = runtime::send(manager, "gyroData", &[]);
        let rotation_rate = send_triple(gyro_sample, "rotationRate");
        assert!((rotation_rate.x - 0.1).abs() < EPSILON);
        assert!((rotation_rate.y - (-0.2)).abs() < EPSILON);
        assert!((rotation_rate.z - 0.3).abs() < EPSILON);

        let magnetometer_sample = runtime::send(manager, "magnetometerData", &[]);
        let field = send_triple(magnetometer_sample, "magneticField");
        assert!((field.x - 12.0).abs() < EPSILON);
        assert!((field.y - (-34.0)).abs() < EPSILON);
        assert!((field.z - 56.0).abs() < EPSILON);

        let motion = runtime::send(manager, "deviceMotion", &[]);
        assert_ne!(motion, 0);
        let gravity = send_triple(motion, "gravity");
        assert!(gravity.x.abs() < EPSILON);
        assert!((gravity.y - (-1.0)).abs() < EPSILON);
        assert!(gravity.z.abs() < EPSILON);
        let user_acceleration = send_triple(motion, "userAcceleration");
        assert!((user_acceleration.x - 0.5).abs() < EPSILON);
        assert!(user_acceleration.y.abs() < EPSILON);
        assert!(user_acceleration.z.abs() < EPSILON);
        let calibrated = send_calibrated_field(motion, "magneticField");
        assert_eq!(calibrated.accuracy, 2);
        assert!((calibrated.field.z - 56.0).abs() < EPSILON);

        let attitude = runtime::send(motion, "attitude", &[]);
        assert!((send_f64(attitude, "pitch") - HALF_PI).abs() < EPSILON);
        let matrix = send_rotation_matrix(attitude, "rotationMatrix");
        assert!((matrix.entries[7] - 1.0).abs() < EPSILON);

        // Copying and multiplying by inverse yields identity without mutating the reference copy.
        let reference = runtime::send(attitude, "copy", &[]);
        runtime::send(attitude, "multiplyByInverseOfAttitude:", &[reference]);
        let relative = send_quaternion(attitude, "quaternion");
        assert!(relative.x.abs() < EPSILON);
        assert!(relative.y.abs() < EPSILON);
        assert!(relative.z.abs() < EPSILON);
        assert!((relative.w - 1.0).abs() < EPSILON);
        assert!((send_f64(reference, "pitch") - HALF_PI).abs() < EPSILON);
        counted::release(reference);
        counted::pool_pop(pool);

        runtime::send(manager, "stopAccelerometerUpdates", &[]);
        runtime::send(manager, "stopGyroUpdates", &[]);
        runtime::send(manager, "stopMagnetometerUpdates", &[]);
        runtime::send(manager, "stopDeviceMotionUpdates", &[]);
        assert_eq!(runtime::send(manager, "isAccelerometerActive", &[]) & 0xFF, 0);
        assert_eq!(runtime::send(manager, "isDeviceMotionActive", &[]) & 0xFF, 0);
        assert_eq!(runtime::send(manager, "attitudeReferenceFrame", &[]), 0);
        assert_eq!(runtime::send(manager, "deviceMotion", &[]), 0);
        counted::release(manager);
        assert!(!counted::is_tracked(manager));
    });
}

#[test]
fn motion_manager_push_handlers_deliver_on_main_and_background_queues() {
    let _guard = setup_motion_test();
    run_loop::as_main(|| {
        set_hardware_availability(true, true, false, true);
        let manager = runtime::send(
            runtime::send(runtime::class_named("CMMotionManager"), "alloc", &[]),
            "init",
            &[],
        );
        let queues = runtime::class_named("NSOperationQueue");
        let main_queue = runtime::send(queues, "mainQueue", &[]);
        let background_queue = runtime::send(runtime::send(queues, "alloc", &[]), "init", &[]);

        let accelerometer_block = make_test_block(test_accelerometer_block_invoke);
        let gyroscope_block = make_test_block(test_gyroscope_block_invoke);
        runtime::send(
            manager,
            "startAccelerometerUpdatesToQueue:withHandler:",
            &[main_queue, &*accelerometer_block as *const TestMotionBlock as usize],
        );
        runtime::send(
            manager,
            "startGyroUpdatesToQueue:withHandler:",
            &[background_queue, &*gyroscope_block as *const TestMotionBlock as usize],
        );

        deliver_accelerometer(-0.25, 0.75, -0.5, 30.0);
        deliver_gyroscope(1.5, -2.5, 3.5, 30.0);
        run_loop::run_main_loop_briefly();
        runtime::send(background_queue, "waitUntilAllOperationsAreFinished", &[]);

        assert_eq!(accelerometer_block.hits.load(Ordering::SeqCst), 1);
        assert_eq!(accelerometer_block.last_error.load(Ordering::SeqCst), 0);
        assert!((f64::from_bits(accelerometer_block.last_y_bits.load(Ordering::SeqCst) as u64) - 0.75).abs() < EPSILON);

        assert_eq!(gyroscope_block.hits.load(Ordering::SeqCst), 1);
        assert_eq!(gyroscope_block.last_error.load(Ordering::SeqCst), 0);
        assert!((f64::from_bits(gyroscope_block.last_z_bits.load(Ordering::SeqCst) as u64) - 3.5).abs() < EPSILON);

        runtime::send(manager, "stopAccelerometerUpdates", &[]);
        runtime::send(manager, "stopGyroUpdates", &[]);
        deliver_accelerometer(0.0, -1.0, 0.0, 31.0);
        deliver_gyroscope(0.0, 0.0, 0.0, 31.0);
        run_loop::run_main_loop_briefly();
        assert_eq!(accelerometer_block.hits.load(Ordering::SeqCst), 1);
        assert_eq!(gyroscope_block.hits.load(Ordering::SeqCst), 1);
        counted::release(manager);
    });
}

#[test]
fn ui_device_tracks_physical_orientation_notifications_and_shake_events() {
    let _guard = setup_motion_test();
    run_loop::as_main(|| {
        let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
        assert_eq!(
            runtime::send(device, "isGeneratingDeviceOrientationNotifications", &[]) & 0xFF,
            0
        );

        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let observer = runtime::alloc_instance(runtime::class_named("MotionTestOrientationObserver"));
        runtime::send(
            center,
            "addObserver:selector:name:object:",
            &[
                observer,
                runtime::sel("onOrientation:"),
                string::make("UIDeviceOrientationDidChangeNotification"),
                device,
            ],
        );

        // Nested begin/end counting keeps notifications active until balanced.
        runtime::send(device, "beginGeneratingDeviceOrientationNotifications", &[]);
        runtime::send(device, "beginGeneratingDeviceOrientationNotifications", &[]);
        assert_eq!(
            runtime::send(device, "isGeneratingDeviceOrientationNotifications", &[]) & 0xFF,
            1
        );

        // Portrait (1) -> PortraitUpsideDown (2) -> LandscapeLeft (3) -> FaceUp (5).
        deliver_accelerometer(0.0, -1.0, 0.0, 40.0);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 1);
        assert_eq!(ORIENTATION_NOTIFICATIONS.load(Ordering::SeqCst), 1);

        deliver_accelerometer(0.0, 1.0, 0.0, 40.1);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 2);
        assert_eq!(LAST_NOTIFIED_ORIENTATION.load(Ordering::SeqCst), 2);

        deliver_accelerometer(-1.0, 0.0, 0.0, 40.2);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 3);

        deliver_accelerometer(0.0, 0.0, -1.0, 40.3);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 5);

        // A violent shake spike (> 1.8 g) does not flip orientation, and triggers UIResponder shake.
        let window = runtime::send(
            runtime::send(runtime::class_named("UIWindow"), "alloc", &[]),
            "init",
            &[],
        );
        let controller = runtime::send(
            runtime::send(runtime::class_named("MotionTestShakeController"), "alloc", &[]),
            "init",
            &[],
        );
        runtime::send(window, "setRootViewController:", &[controller]);
        runtime::send(window, "makeKeyAndVisible", &[]);

        deliver_accelerometer(3.2, 0.0, -1.0, 40.4);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 5);
        assert_eq!(SHAKE_BEGAN_COUNT.load(Ordering::SeqCst), 1);
        assert_eq!(LAST_MOTION_EVENT_TYPE.load(Ordering::SeqCst), 1);
        assert_eq!(LAST_MOTION_EVENT_SUBTYPE.load(Ordering::SeqCst), 1);

        deliver_accelerometer(0.0, 0.0, -1.0, 40.9);
        run_loop::run_main_loop_briefly();
        assert_eq!(SHAKE_ENDED_COUNT.load(Ordering::SeqCst), 1);

        // Ending once leaves generating active; ending twice turns it off.
        runtime::send(device, "endGeneratingDeviceOrientationNotifications", &[]);
        assert_eq!(
            runtime::send(device, "isGeneratingDeviceOrientationNotifications", &[]) & 0xFF,
            1
        );
        runtime::send(device, "endGeneratingDeviceOrientationNotifications", &[]);
        assert_eq!(
            runtime::send(device, "isGeneratingDeviceOrientationNotifications", &[]) & 0xFF,
            0
        );
        let count_before = ORIENTATION_NOTIFICATIONS.load(Ordering::SeqCst);
        deliver_accelerometer(1.0, 0.0, 0.0, 41.0);
        run_loop::run_main_loop_briefly();
        assert_eq!(runtime::send(device, "orientation", &[]), 4);
        assert_eq!(ORIENTATION_NOTIFICATIONS.load(Ordering::SeqCst), count_before);

        runtime::send(center, "removeObserver:", &[observer]);
    });
}

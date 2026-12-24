//! Reference-counted CoreMotion sample classes (`CMLogItem`, accelerometer, gyro, magnetometer, device motion).
//!
//! Used by `super::mod` to register CoreMotion data classes and allocate immutable per-sample
//! instances for `CMMotionManager` pull getters and queued block callbacks.
//!
//! Uses `super::attitude`, `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: payload types and class registry, `register_sample_classes`, sample factory
//! functions, lifecycle/storage helpers, and Objective-C method handlers.

use std::sync::OnceLock;

use super::attitude::{
    make_attitude, read_attitude_state, register_attitude, AttitudeState, CalibratedMagneticField, Triple,
    DEFAULT_RETAIN_COUNT, PAYLOAD_OFFSET, SAMPLE_INSTANCE_SIZE, UNAVAILABLE_HEADING,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

#[derive(Clone, Copy)]
struct LogPayload {
    timestamp: f64,
}

#[derive(Clone, Copy)]
struct TriplePayload {
    timestamp: f64,
    vector: Triple,
}

#[derive(Clone, Copy)]
struct DeviceMotionPayload {
    timestamp: f64,
    attitude: Id,
    rotation_rate: Triple,
    gravity: Triple,
    user_acceleration: Triple,
    magnetic_field: CalibratedMagneticField,
    heading: f64,
}

struct SampleClasses {
    log_item: Class,
    accelerometer: Class,
    gyroscope: Class,
    magnetometer: Class,
    device_motion: Class,
}

static CLASSES: OnceLock<SampleClasses> = OnceLock::new();

/// Registers `CMLogItem`, `CMAccelerometerData`, `CMGyroData`, `CMMagnetometerData`, `CMAttitude`,
/// and `CMDeviceMotion`.
pub(super) fn register_sample_classes() {
    register_attitude();

    let log_item = define_class("CMLogItem", "NSObject", SAMPLE_INSTANCE_SIZE);
    counted::count_class(log_item);
    register_counted_lifecycle(log_item, log_alloc, log_alloc_with_zone, log_dealloc, log_copy);
    methods(log_item, &[("timestamp", log_timestamp as usize)]);

    let accelerometer = define_class("CMAccelerometerData", "CMLogItem", SAMPLE_INSTANCE_SIZE);
    counted::count_class(accelerometer);
    register_counted_lifecycle(
        accelerometer,
        triple_alloc,
        triple_alloc_with_zone,
        triple_dealloc,
        triple_copy,
    );
    methods(
        accelerometer,
        &[
            ("timestamp", triple_timestamp as usize),
            ("acceleration", triple_vector as usize),
        ],
    );

    let gyroscope = define_class("CMGyroData", "CMLogItem", SAMPLE_INSTANCE_SIZE);
    counted::count_class(gyroscope);
    register_counted_lifecycle(
        gyroscope,
        triple_alloc,
        triple_alloc_with_zone,
        triple_dealloc,
        triple_copy,
    );
    methods(
        gyroscope,
        &[
            ("timestamp", triple_timestamp as usize),
            ("rotationRate", triple_vector as usize),
        ],
    );

    let magnetometer = define_class("CMMagnetometerData", "CMLogItem", SAMPLE_INSTANCE_SIZE);
    counted::count_class(magnetometer);
    register_counted_lifecycle(
        magnetometer,
        triple_alloc,
        triple_alloc_with_zone,
        triple_dealloc,
        triple_copy,
    );
    methods(
        magnetometer,
        &[
            ("timestamp", triple_timestamp as usize),
            ("magneticField", triple_vector as usize),
        ],
    );

    let device_motion = define_class("CMDeviceMotion", "CMLogItem", SAMPLE_INSTANCE_SIZE);
    counted::count_class(device_motion);
    register_counted_lifecycle(
        device_motion,
        device_motion_alloc,
        device_motion_alloc_with_zone,
        device_motion_dealloc,
        device_motion_copy,
    );
    methods(
        device_motion,
        &[
            ("timestamp", device_motion_timestamp as usize),
            ("attitude", device_motion_attitude as usize),
            ("rotationRate", device_motion_rotation_rate as usize),
            ("gravity", device_motion_gravity as usize),
            ("userAcceleration", device_motion_user_acceleration as usize),
            ("magneticField", device_motion_magnetic_field as usize),
            ("heading", device_motion_heading as usize),
        ],
    );

    let _ = CLASSES.set(SampleClasses {
        log_item,
        accelerometer,
        gyroscope,
        magnetometer,
        device_motion,
    });
}

/// Allocates a `+1` tracked `CMAccelerometerData` holding `acceleration` and `timestamp`.
pub(super) fn make_accelerometer_data(acceleration: Triple, timestamp: f64) -> Id {
    make_triple_sample(sample_classes().accelerometer, acceleration, timestamp)
}

/// Allocates a `+1` tracked `CMGyroData` holding `rotation_rate` and `timestamp`.
pub(super) fn make_gyroscope_data(rotation_rate: Triple, timestamp: f64) -> Id {
    make_triple_sample(sample_classes().gyroscope, rotation_rate, timestamp)
}

/// Allocates a `+1` tracked `CMMagnetometerData` holding `magnetic_field` and `timestamp`.
pub(super) fn make_magnetometer_data(magnetic_field: Triple, timestamp: f64) -> Id {
    make_triple_sample(sample_classes().magnetometer, magnetic_field, timestamp)
}

/// Allocates a `+1` tracked `CMDeviceMotion` with its own owned `CMAttitude` instance.
pub(super) fn make_device_motion(
    attitude_state: AttitudeState,
    rotation_rate: Triple,
    gravity: Triple,
    user_acceleration: Triple,
    magnetic_field: CalibratedMagneticField,
    heading: f64,
    timestamp: f64,
) -> Id {
    let classes = sample_classes();
    let attitude = make_attitude(attitude_state);
    let object = alloc_tracked(classes.device_motion, clean_up_device_motion);
    write_payload(
        object,
        DeviceMotionPayload {
            timestamp,
            attitude,
            rotation_rate,
            gravity,
            user_acceleration,
            magnetic_field,
            heading,
        },
    );
    object
}

fn sample_classes() -> &'static SampleClasses {
    CLASSES
        .get()
        .expect("CoreMotion sample classes must be registered before creating samples")
}

fn register_counted_lifecycle(
    class: Class,
    alloc: extern "C" fn(Class, Sel) -> Id,
    alloc_with_zone: extern "C" fn(Class, Sel, usize) -> Id,
    dealloc: extern "C" fn(Id, Sel),
    copy: extern "C" fn(Id, Sel, usize) -> Id,
) {
    class_methods(
        class,
        &[("alloc", alloc as usize), ("allocWithZone:", alloc_with_zone as usize)],
    );
    methods(
        class,
        &[
            ("retain", sample_retain as usize),
            ("release", sample_release as usize),
            ("autorelease", sample_autorelease as usize),
            ("retainCount", sample_retain_count as usize),
            ("dealloc", dealloc as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

fn alloc_tracked(class: Class, clean_up: fn(Id)) -> Id {
    let object = runtime::alloc_instance(class);
    if is_sample_class(class) {
        counted::track(object, clean_up);
    }
    object
}

fn is_sample_class(class: Class) -> bool {
    CLASSES.get().is_some_and(|classes| {
        class == classes.log_item
            || class == classes.accelerometer
            || class == classes.gyroscope
            || class == classes.magnetometer
            || class == classes.device_motion
    })
}

fn write_payload<Payload>(object: Id, payload: Payload) {
    let boxed = Box::into_raw(Box::new(payload)) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = boxed };
}

fn read_payload<Payload: Copy>(object: Id) -> Option<Payload> {
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const Payload) };
    (!pointer.is_null()).then(|| unsafe { *pointer })
}

fn drop_payload<Payload>(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut Payload;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        unsafe { drop(Box::from_raw(pointer)) };
    }
    runtime::object_finished(object);
}

fn make_triple_sample(class: Class, vector: Triple, timestamp: f64) -> Id {
    let object = alloc_tracked(class, drop_payload::<TriplePayload>);
    write_payload(object, TriplePayload { timestamp, vector });
    object
}

fn clean_up_device_motion(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut DeviceMotionPayload;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        let payload = unsafe { Box::from_raw(pointer) };
        if payload.attitude != 0 {
            counted::release(payload.attitude);
        }
    }
    runtime::object_finished(object);
}

extern "C" fn sample_retain(this: Id, _selector: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn sample_release(this: Id, _selector: Sel) {
    counted::root_release(this);
}

extern "C" fn sample_autorelease(this: Id, _selector: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn sample_retain_count(this: Id, _selector: Sel) -> usize {
    counted::count(this).unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn log_alloc(class: Class, _selector: Sel) -> Id {
    alloc_tracked(class, drop_payload::<LogPayload>)
}

extern "C" fn log_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_tracked(class, drop_payload::<LogPayload>)
}

extern "C" fn log_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        drop_payload::<LogPayload>(this);
    }
}

extern "C" fn log_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let payload = read_payload::<LogPayload>(this).unwrap_or(LogPayload { timestamp: 0.0 });
    let copy = alloc_tracked(sample_classes().log_item, drop_payload::<LogPayload>);
    write_payload(copy, payload);
    copy
}

extern "C" fn log_timestamp(this: Id, _selector: Sel) -> f64 {
    read_payload::<LogPayload>(this).map_or(0.0, |payload| payload.timestamp)
}

extern "C" fn triple_alloc(class: Class, _selector: Sel) -> Id {
    alloc_tracked(class, drop_payload::<TriplePayload>)
}

extern "C" fn triple_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_tracked(class, drop_payload::<TriplePayload>)
}

extern "C" fn triple_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        drop_payload::<TriplePayload>(this);
    }
}

extern "C" fn triple_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let payload = read_payload::<TriplePayload>(this).unwrap_or(TriplePayload {
        timestamp: 0.0,
        vector: Triple::default(),
    });
    make_triple_sample(class, payload.vector, payload.timestamp)
}

extern "C" fn triple_timestamp(this: Id, _selector: Sel) -> f64 {
    read_payload::<TriplePayload>(this).map_or(0.0, |payload| payload.timestamp)
}

extern "C" fn triple_vector(this: Id, _selector: Sel) -> Triple {
    read_payload::<TriplePayload>(this).map_or_else(Triple::default, |payload| payload.vector)
}

extern "C" fn device_motion_alloc(class: Class, _selector: Sel) -> Id {
    alloc_tracked(class, clean_up_device_motion)
}

extern "C" fn device_motion_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_tracked(class, clean_up_device_motion)
}

extern "C" fn device_motion_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        clean_up_device_motion(this);
    }
}

extern "C" fn device_motion_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let payload = read_payload::<DeviceMotionPayload>(this).unwrap_or(DeviceMotionPayload {
        timestamp: 0.0,
        attitude: 0,
        rotation_rate: Triple::default(),
        gravity: Triple::default(),
        user_acceleration: Triple::default(),
        magnetic_field: CalibratedMagneticField::default(),
        heading: UNAVAILABLE_HEADING,
    });
    make_device_motion(
        read_attitude_state(payload.attitude),
        payload.rotation_rate,
        payload.gravity,
        payload.user_acceleration,
        payload.magnetic_field,
        payload.heading,
        payload.timestamp,
    )
}

extern "C" fn device_motion_timestamp(this: Id, _selector: Sel) -> f64 {
    read_payload::<DeviceMotionPayload>(this).map_or(0.0, |payload| payload.timestamp)
}

extern "C" fn device_motion_attitude(this: Id, _selector: Sel) -> Id {
    read_payload::<DeviceMotionPayload>(this).map_or(0, |payload| payload.attitude)
}

extern "C" fn device_motion_rotation_rate(this: Id, _selector: Sel) -> Triple {
    read_payload::<DeviceMotionPayload>(this).map_or_else(Triple::default, |payload| payload.rotation_rate)
}

extern "C" fn device_motion_gravity(this: Id, _selector: Sel) -> Triple {
    read_payload::<DeviceMotionPayload>(this).map_or_else(Triple::default, |payload| payload.gravity)
}

extern "C" fn device_motion_user_acceleration(this: Id, _selector: Sel) -> Triple {
    read_payload::<DeviceMotionPayload>(this).map_or_else(Triple::default, |payload| payload.user_acceleration)
}

extern "C" fn device_motion_magnetic_field(this: Id, _selector: Sel) -> CalibratedMagneticField {
    read_payload::<DeviceMotionPayload>(this)
        .map_or_else(CalibratedMagneticField::default, |payload| payload.magnetic_field)
}

extern "C" fn device_motion_heading(this: Id, _selector: Sel) -> f64 {
    read_payload::<DeviceMotionPayload>(this).map_or(UNAVAILABLE_HEADING, |payload| payload.heading)
}

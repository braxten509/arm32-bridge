//! Objective-C `CMMotionManager` class registration, channel control, and pull getters.
//!
//! Used by `super::register` to expose the full `CMMotionManager` API across accelerometer,
//! gyroscope, magnetometer, and fused device-motion sensors.
//!
//! Uses `super::attitude`, `super::{build_channel_sample, channel_sequence_and_timestamp, lock_hub,
//! schedule_flush, HardwareAvailability, ReleasedResources, SensorChannel}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: manager constants, `register_manager`, channel start/stop and pull-sample
//! helpers, and `CMMotionManager` Objective-C methods.

use std::sync::OnceLock;

use super::attitude::{
    DEFAULT_RETAIN_COUNT, REFERENCE_FRAME_ARBITRARY_VERTICAL, REFERENCE_FRAME_CORRECTED_VERTICAL,
    REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL, REFERENCE_FRAME_NONE,
};
use super::{
    build_channel_sample, channel_sequence_and_timestamp, lock_hub, schedule_flush, HardwareAvailability,
    ReleasedResources, SensorChannel,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

const MANAGER_INSTANCE_SIZE: usize = 8;

static MANAGER_CLASS: OnceLock<Class> = OnceLock::new();

/// Registers `CMMotionManager` and all of its class and instance methods.
pub(super) fn register_manager() {
    let motion = define_class("CMMotionManager", "NSObject", MANAGER_INSTANCE_SIZE);
    counted::count_class(motion);
    let _ = MANAGER_CLASS.set(motion);
    class_methods(
        motion,
        &[
            ("alloc", manager_alloc as usize),
            ("allocWithZone:", manager_alloc_with_zone as usize),
            (
                "availableAttitudeReferenceFrames",
                manager_class_available_reference_frames as usize,
            ),
        ],
    );
    methods(
        motion,
        &[
            ("init", manager_init as usize),
            ("retain", manager_retain as usize),
            ("release", manager_release as usize),
            ("autorelease", manager_autorelease as usize),
            ("retainCount", manager_retain_count as usize),
            ("dealloc", manager_dealloc as usize),
            ("isDeviceMotionAvailable", is_device_motion_available as usize),
            ("isAccelerometerAvailable", is_accelerometer_available as usize),
            ("isGyroAvailable", is_gyroscope_available as usize),
            ("isMagnetometerAvailable", is_magnetometer_available as usize),
            ("isDeviceMotionActive", is_device_motion_active as usize),
            ("isAccelerometerActive", is_accelerometer_active as usize),
            ("isGyroActive", is_gyroscope_active as usize),
            ("isMagnetometerActive", is_magnetometer_active as usize),
            ("deviceMotion", device_motion_data as usize),
            ("accelerometerData", accelerometer_data as usize),
            ("gyroData", gyroscope_data as usize),
            ("magnetometerData", magnetometer_data as usize),
            ("deviceMotionUpdateInterval", device_motion_interval as usize),
            ("setDeviceMotionUpdateInterval:", set_device_motion_interval as usize),
            ("accelerometerUpdateInterval", accelerometer_interval as usize),
            ("setAccelerometerUpdateInterval:", set_accelerometer_interval as usize),
            ("gyroUpdateInterval", gyroscope_interval as usize),
            ("setGyroUpdateInterval:", set_gyroscope_interval as usize),
            ("magnetometerUpdateInterval", magnetometer_interval as usize),
            ("setMagnetometerUpdateInterval:", set_magnetometer_interval as usize),
            ("attitudeReferenceFrame", attitude_reference_frame as usize),
            (
                "availableAttitudeReferenceFrames",
                manager_available_reference_frames as usize,
            ),
            ("showsDeviceMovementDisplay", shows_movement_display as usize),
            ("setShowsDeviceMovementDisplay:", set_shows_movement_display as usize),
            ("startDeviceMotionUpdates", start_device_motion_updates as usize),
            (
                "startDeviceMotionUpdatesToQueue:withHandler:",
                start_device_motion_with_handler as usize,
            ),
            (
                "startDeviceMotionUpdatesUsingReferenceFrame:",
                start_device_motion_with_frame as usize,
            ),
            (
                "startDeviceMotionUpdatesUsingReferenceFrame:toQueue:withHandler:",
                start_device_motion_with_frame_handler as usize,
            ),
            ("stopDeviceMotionUpdates", stop_device_motion_updates as usize),
            ("startAccelerometerUpdates", start_accelerometer_updates as usize),
            (
                "startAccelerometerUpdatesToQueue:withHandler:",
                start_accelerometer_with_handler as usize,
            ),
            ("stopAccelerometerUpdates", stop_accelerometer_updates as usize),
            ("startGyroUpdates", start_gyroscope_updates as usize),
            (
                "startGyroUpdatesToQueue:withHandler:",
                start_gyroscope_with_handler as usize,
            ),
            ("stopGyroUpdates", stop_gyroscope_updates as usize),
            ("startMagnetometerUpdates", start_magnetometer_updates as usize),
            (
                "startMagnetometerUpdatesToQueue:withHandler:",
                start_magnetometer_with_handler as usize,
            ),
            ("stopMagnetometerUpdates", stop_magnetometer_updates as usize),
            // Ours: what SwiftUI's `deviceMotionAnchor` asks for.
            ("gamebridgeSetAnchorTurns:", set_anchor_turns as usize),
        ],
    );
}

/// Reports only the reference frames this bridge can genuinely produce from Android sensors.
///
/// `XTrueNorthZVertical` is intentionally omitted because magnetic declination is not computed.
fn available_reference_frames(hardware: HardwareAvailability) -> usize {
    if !hardware.device_motion {
        return REFERENCE_FRAME_NONE;
    }
    let mut frames = REFERENCE_FRAME_ARBITRARY_VERTICAL;
    if hardware.magnetic_attitude {
        frames |= REFERENCE_FRAME_CORRECTED_VERTICAL | REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL;
    }
    frames
}

fn sensor_available(hardware: HardwareAvailability, kind: SensorChannel) -> bool {
    match kind {
        SensorChannel::Accelerometer => hardware.accelerometer,
        SensorChannel::Gyroscope => hardware.gyroscope,
        SensorChannel::Magnetometer => hardware.magnetometer,
        SensorChannel::DeviceMotion => hardware.device_motion,
    }
}

fn start_channel(this: Id, kind: SensorChannel, queue: Id, handler: usize, reference_frame: Option<usize>) {
    let copied_handler = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let mut released = ReleasedResources::new();
    let should_schedule = {
        let mut hub = lock_hub();
        let frame_supported =
            reference_frame.is_none_or(|frame| (available_reference_frames(hub.hardware) & frame) != 0);
        if !sensor_available(hub.hardware, kind) || !frame_supported {
            if copied_handler != 0 {
                released.handlers.push(copied_handler);
            }
            false
        } else {
            let manager = hub.managers.entry(this).or_default();
            if let Some(frame) = reference_frame {
                manager.reference_frame = frame;
                manager.initial_yaw_offset = None;
            }
            let channel = manager.channel_mut(kind);
            released.take_channel(channel);
            channel.active = true;
            if copied_handler != 0 {
                channel.handler = copied_handler;
                if queue != 0 {
                    counted::keep(queue);
                    channel.queue = queue;
                }
            }
            copied_handler != 0 && channel_sequence_and_timestamp(&hub, kind).is_some()
        }
    };
    released.release_all();
    if should_schedule {
        schedule_flush();
    }
}

fn stop_channel(this: Id, kind: SensorChannel) {
    let mut released = ReleasedResources::new();
    {
        let mut hub = lock_hub();
        if let Some(manager) = hub.managers.get_mut(&this) {
            released.take_channel(manager.channel_mut(kind));
            if kind == SensorChannel::DeviceMotion {
                manager.reference_frame = REFERENCE_FRAME_NONE;
                manager.initial_yaw_offset = None;
            }
        }
    }
    released.release_all();
}

fn pull_channel_sample(this: Id, kind: SensorChannel) -> Id {
    let mut released = ReleasedResources::new();
    let result = {
        let mut hub = lock_hub();
        let active = hub
            .managers
            .get(&this)
            .is_some_and(|manager| manager.channel(kind).active);
        if !active {
            0
        } else if let Some((sequence, _)) = channel_sequence_and_timestamp(&hub, kind) {
            let cached = hub.managers.get(&this).and_then(|manager| {
                let channel = manager.channel(kind);
                (channel.cached_sample != 0 && channel.last_cached_sequence == sequence)
                    .then_some(channel.cached_sample)
            });
            if let Some(existing) = cached {
                counted::retain(existing)
            } else if let Some((fresh, built_sequence, _)) = build_channel_sample(&mut hub, this, kind) {
                if let Some(manager) = hub.managers.get_mut(&this) {
                    let channel = manager.channel_mut(kind);
                    let previous = std::mem::replace(&mut channel.cached_sample, fresh);
                    if previous != 0 {
                        released.samples.push(previous);
                    }
                    channel.last_cached_sequence = built_sequence;
                }
                counted::retain(fresh)
            } else {
                0
            }
        } else {
            0
        }
    };
    released.release_all();
    if result != 0 {
        counted::autorelease(result);
    }
    result
}

fn read_channel_active(this: Id, kind: SensorChannel) -> bool {
    lock_hub()
        .managers
        .get(&this)
        .is_some_and(|manager| manager.channel(kind).active)
}

fn read_channel_interval(this: Id, kind: SensorChannel) -> f64 {
    lock_hub()
        .managers
        .get(&this)
        .map_or(0.0, |manager| manager.channel(kind).update_interval)
}

fn write_channel_interval(this: Id, kind: SensorChannel, interval: f64) {
    let mut hub = lock_hub();
    hub.managers.entry(this).or_default().channel_mut(kind).update_interval = interval;
}

fn alloc_manager(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    if MANAGER_CLASS.get().copied() == Some(class) {
        counted::track(object, clean_up_manager);
    }
    lock_hub().managers.entry(object).or_default();
    object
}

fn clean_up_manager(object: Id) {
    let mut released = ReleasedResources::new();
    {
        let mut hub = lock_hub();
        if let Some(mut manager) = hub.managers.remove(&object) {
            released.take_channel(&mut manager.accelerometer);
            released.take_channel(&mut manager.gyroscope);
            released.take_channel(&mut manager.magnetometer);
            released.take_channel(&mut manager.device_motion);
        }
    }
    released.release_all();
    runtime::object_finished(object);
}

extern "C" fn manager_alloc(class: Class, _selector: Sel) -> Id {
    alloc_manager(class)
}

extern "C" fn manager_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_manager(class)
}

extern "C" fn manager_init(this: Id, _selector: Sel) -> Id {
    lock_hub().managers.entry(this).or_default();
    this
}

extern "C" fn manager_retain(this: Id, _selector: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn manager_release(this: Id, _selector: Sel) {
    counted::root_release(this);
}

extern "C" fn manager_autorelease(this: Id, _selector: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn manager_retain_count(this: Id, _selector: Sel) -> usize {
    counted::count(this).unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn manager_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        clean_up_manager(this);
    }
}

extern "C" fn manager_class_available_reference_frames(_class: Class, _selector: Sel) -> usize {
    available_reference_frames(lock_hub().hardware)
}

extern "C" fn manager_available_reference_frames(_this: Id, _selector: Sel) -> usize {
    available_reference_frames(lock_hub().hardware)
}

extern "C" fn is_device_motion_available(_this: Id, _selector: Sel) -> bool {
    lock_hub().hardware.device_motion
}

extern "C" fn is_accelerometer_available(_this: Id, _selector: Sel) -> bool {
    lock_hub().hardware.accelerometer
}

extern "C" fn is_gyroscope_available(_this: Id, _selector: Sel) -> bool {
    lock_hub().hardware.gyroscope
}

extern "C" fn is_magnetometer_available(_this: Id, _selector: Sel) -> bool {
    lock_hub().hardware.magnetometer
}

extern "C" fn is_device_motion_active(this: Id, _selector: Sel) -> bool {
    read_channel_active(this, SensorChannel::DeviceMotion)
}

extern "C" fn is_accelerometer_active(this: Id, _selector: Sel) -> bool {
    read_channel_active(this, SensorChannel::Accelerometer)
}

extern "C" fn is_gyroscope_active(this: Id, _selector: Sel) -> bool {
    read_channel_active(this, SensorChannel::Gyroscope)
}

extern "C" fn is_magnetometer_active(this: Id, _selector: Sel) -> bool {
    read_channel_active(this, SensorChannel::Magnetometer)
}

extern "C" fn device_motion_data(this: Id, _selector: Sel) -> Id {
    pull_channel_sample(this, SensorChannel::DeviceMotion)
}

extern "C" fn accelerometer_data(this: Id, _selector: Sel) -> Id {
    pull_channel_sample(this, SensorChannel::Accelerometer)
}

extern "C" fn gyroscope_data(this: Id, _selector: Sel) -> Id {
    pull_channel_sample(this, SensorChannel::Gyroscope)
}

extern "C" fn magnetometer_data(this: Id, _selector: Sel) -> Id {
    pull_channel_sample(this, SensorChannel::Magnetometer)
}

extern "C" fn device_motion_interval(this: Id, _selector: Sel) -> f64 {
    read_channel_interval(this, SensorChannel::DeviceMotion)
}

extern "C" fn set_device_motion_interval(this: Id, _selector: Sel, interval: f64) {
    write_channel_interval(this, SensorChannel::DeviceMotion, interval);
}

extern "C" fn accelerometer_interval(this: Id, _selector: Sel) -> f64 {
    read_channel_interval(this, SensorChannel::Accelerometer)
}

extern "C" fn set_accelerometer_interval(this: Id, _selector: Sel, interval: f64) {
    write_channel_interval(this, SensorChannel::Accelerometer, interval);
}

extern "C" fn gyroscope_interval(this: Id, _selector: Sel) -> f64 {
    read_channel_interval(this, SensorChannel::Gyroscope)
}

extern "C" fn set_gyroscope_interval(this: Id, _selector: Sel, interval: f64) {
    write_channel_interval(this, SensorChannel::Gyroscope, interval);
}

extern "C" fn magnetometer_interval(this: Id, _selector: Sel) -> f64 {
    read_channel_interval(this, SensorChannel::Magnetometer)
}

extern "C" fn set_magnetometer_interval(this: Id, _selector: Sel, interval: f64) {
    write_channel_interval(this, SensorChannel::Magnetometer, interval);
}

extern "C" fn attitude_reference_frame(this: Id, _selector: Sel) -> usize {
    lock_hub()
        .managers
        .get(&this)
        .map_or(REFERENCE_FRAME_NONE, |manager| manager.reference_frame)
}

extern "C" fn shows_movement_display(this: Id, _selector: Sel) -> bool {
    lock_hub()
        .managers
        .get(&this)
        .is_some_and(|manager| manager.shows_device_movement_display)
}

extern "C" fn set_shows_movement_display(this: Id, _selector: Sel, value: u8) {
    lock_hub()
        .managers
        .entry(this)
        .or_default()
        .shows_device_movement_display = value != 0;
}

extern "C" fn set_anchor_turns(this: Id, _selector: Sel, turns: isize) {
    lock_hub().managers.entry(this).or_default().anchor_turns = turns.rem_euclid(4) as u8;
}

extern "C" fn start_device_motion_updates(this: Id, _selector: Sel) {
    start_channel(
        this,
        SensorChannel::DeviceMotion,
        0,
        0,
        Some(REFERENCE_FRAME_ARBITRARY_VERTICAL),
    );
}

extern "C" fn start_device_motion_with_handler(this: Id, _selector: Sel, queue: Id, handler: usize) {
    start_channel(
        this,
        SensorChannel::DeviceMotion,
        queue,
        handler,
        Some(REFERENCE_FRAME_ARBITRARY_VERTICAL),
    );
}

extern "C" fn start_device_motion_with_frame(this: Id, _selector: Sel, frame: usize) {
    let selected = if frame == REFERENCE_FRAME_NONE {
        REFERENCE_FRAME_ARBITRARY_VERTICAL
    } else {
        frame
    };
    start_channel(this, SensorChannel::DeviceMotion, 0, 0, Some(selected));
}

extern "C" fn start_device_motion_with_frame_handler(
    this: Id,
    _selector: Sel,
    frame: usize,
    queue: Id,
    handler: usize,
) {
    let selected = if frame == REFERENCE_FRAME_NONE {
        REFERENCE_FRAME_ARBITRARY_VERTICAL
    } else {
        frame
    };
    start_channel(this, SensorChannel::DeviceMotion, queue, handler, Some(selected));
}

extern "C" fn stop_device_motion_updates(this: Id, _selector: Sel) {
    stop_channel(this, SensorChannel::DeviceMotion);
}

extern "C" fn start_accelerometer_updates(this: Id, _selector: Sel) {
    start_channel(this, SensorChannel::Accelerometer, 0, 0, None);
}

extern "C" fn start_accelerometer_with_handler(this: Id, _selector: Sel, queue: Id, handler: usize) {
    start_channel(this, SensorChannel::Accelerometer, queue, handler, None);
}

extern "C" fn stop_accelerometer_updates(this: Id, _selector: Sel) {
    stop_channel(this, SensorChannel::Accelerometer);
}

extern "C" fn start_gyroscope_updates(this: Id, _selector: Sel) {
    start_channel(this, SensorChannel::Gyroscope, 0, 0, None);
}

extern "C" fn start_gyroscope_with_handler(this: Id, _selector: Sel, queue: Id, handler: usize) {
    start_channel(this, SensorChannel::Gyroscope, queue, handler, None);
}

extern "C" fn stop_gyroscope_updates(this: Id, _selector: Sel) {
    stop_channel(this, SensorChannel::Gyroscope);
}

extern "C" fn start_magnetometer_updates(this: Id, _selector: Sel) {
    start_channel(this, SensorChannel::Magnetometer, 0, 0, None);
}

extern "C" fn start_magnetometer_with_handler(this: Id, _selector: Sel, queue: Id, handler: usize) {
    start_channel(this, SensorChannel::Magnetometer, queue, handler, None);
}

extern "C" fn stop_magnetometer_updates(this: Id, _selector: Sel) {
    stop_channel(this, SensorChannel::Magnetometer);
}

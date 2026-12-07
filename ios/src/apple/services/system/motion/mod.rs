//! Shared motion-sensor hub bridging hardware readings into CoreMotion, `UIAccelerometer`, and `UIDevice`.
//!
//! Used by `super::register`, `crate::loader::android` (receiving live Android hardware sensor
//! readings via JNI), and `motion_tests`. Coalesces high-rate sensor events onto the main run loop
//! and dispatches active `CMMotionManager` handlers onto their target `NSOperationQueue`.
//!
//! Uses sibling `attitude`, `manager`, and `samples`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::screens::views`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, timing/block constants, hub and queue-delivery
//! types, public hardware ingestion and registration API, main-thread flush, and queue dispatch.

mod attitude;
mod manager;
mod samples;

#[cfg(test)]
mod motion_tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use attitude::{
    attitude_from_gravity, attitude_from_quaternion, gravity_from_quaternion, heading_from_attitude, AttitudeState,
    CalibratedMagneticField, Quaternion, Triple,
};
use samples::{
    make_accelerometer_data, make_device_motion, make_gyroscope_data, make_magnetometer_data, register_sample_classes,
};

use crate::apple::core_data::{run_loop, string};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const MOTION_ERROR_DOMAIN: &str = "CMErrorDomain";
const DEFAULT_UPDATE_INTERVAL: f64 = 1.0 / 60.0;
const MINIMUM_UPDATE_INTERVAL: f64 = 1.0 / 100.0;
/// Low-pass filter weight separating sustained gravity from quick user motion when no rotation vector exists.
const GRAVITY_LOW_PASS_ALPHA: f64 = 0.8;
const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

#[derive(Clone, Copy, Default)]
pub(super) struct HardwareAvailability {
    pub(super) accelerometer: bool,
    pub(super) gyroscope: bool,
    pub(super) magnetometer: bool,
    pub(super) device_motion: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SensorChannel {
    Accelerometer,
    Gyroscope,
    Magnetometer,
    DeviceMotion,
}

#[derive(Default)]
pub(super) struct ChannelState {
    pub(super) active: bool,
    pub(super) update_interval: f64,
    pub(super) queue: Id,
    pub(super) handler: usize,
    pub(super) last_delivered_timestamp: Option<f64>,
    pub(super) last_delivered_sequence: u64,
    pub(super) last_cached_sequence: u64,
    pub(super) cached_sample: Id,
}

#[derive(Default)]
pub(super) struct ManagerState {
    pub(super) accelerometer: ChannelState,
    pub(super) gyroscope: ChannelState,
    pub(super) magnetometer: ChannelState,
    pub(super) device_motion: ChannelState,
    pub(super) reference_frame: usize,
    pub(super) shows_device_movement_display: bool,
}

impl ManagerState {
    pub(super) fn channel(&self, kind: SensorChannel) -> &ChannelState {
        match kind {
            SensorChannel::Accelerometer => &self.accelerometer,
            SensorChannel::Gyroscope => &self.gyroscope,
            SensorChannel::Magnetometer => &self.magnetometer,
            SensorChannel::DeviceMotion => &self.device_motion,
        }
    }

    pub(super) fn channel_mut(&mut self, kind: SensorChannel) -> &mut ChannelState {
        match kind {
            SensorChannel::Accelerometer => &mut self.accelerometer,
            SensorChannel::Gyroscope => &mut self.gyroscope,
            SensorChannel::Magnetometer => &mut self.magnetometer,
            SensorChannel::DeviceMotion => &mut self.device_motion,
        }
    }
}

#[derive(Default)]
pub(super) struct MotionHub {
    pub(super) hardware: HardwareAvailability,
    accelerometer: Option<(Triple, f64)>,
    accelerometer_sequence: u64,
    gyroscope: Option<(Triple, f64)>,
    gyroscope_sequence: u64,
    magnetometer: Option<(CalibratedMagneticField, f64)>,
    magnetometer_sequence: u64,
    attitude: Option<(Quaternion, f64)>,
    attitude_sequence: u64,
    gravity_filter: Option<Triple>,
    device_motion_sequence: u64,
    last_uikit_accelerometer_sequence: u64,
    last_device_orientation_sequence: u64,
    pub(super) managers: HashMap<Id, ManagerState>,
}

pub(super) struct ReleasedResources {
    pub(super) queues: Vec<Id>,
    pub(super) handlers: Vec<usize>,
    pub(super) samples: Vec<Id>,
}

impl ReleasedResources {
    pub(super) fn new() -> Self {
        Self {
            queues: Vec::new(),
            handlers: Vec::new(),
            samples: Vec::new(),
        }
    }

    pub(super) fn take_channel(&mut self, channel: &mut ChannelState) {
        if channel.queue != 0 {
            self.queues.push(std::mem::replace(&mut channel.queue, 0));
        }
        if channel.handler != 0 {
            self.handlers.push(std::mem::replace(&mut channel.handler, 0));
        }
        if channel.cached_sample != 0 {
            self.samples.push(std::mem::replace(&mut channel.cached_sample, 0));
        }
        channel.active = false;
        channel.last_delivered_timestamp = None;
        channel.last_delivered_sequence = 0;
        channel.last_cached_sequence = 0;
    }

    pub(super) fn release_all(self) {
        for handler in self.handlers {
            block_release(handler as *mut BlockHeader);
        }
        for sample in self.samples {
            counted::release(sample);
        }
        for queue in self.queues {
            counted::release(queue);
        }
    }
}

struct PendingDelivery {
    queue: Id,
    handler: usize,
    sample: Id,
}

#[repr(C)]
struct QueuedMotionDelivery {
    header: BlockHeader,
    handler: usize,
    sample: Id,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *const BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

static QUEUED_MOTION_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<QueuedMotionDelivery>(),
    copy: copy_queued_motion,
    dispose: dispose_queued_motion,
};

static HUB: OnceLock<Mutex<MotionHub>> = OnceLock::new();
static FLUSH_PENDING: AtomicBool = AtomicBool::new(false);

/// Records which hardware motion sensors exist on the host device.
pub fn set_hardware_availability(accelerometer: bool, gyroscope: bool, magnetometer: bool, device_motion: bool) {
    let mut hub = lock_hub();
    hub.hardware = HardwareAvailability {
        accelerometer,
        gyroscope,
        magnetometer,
        device_motion,
    };
}

/// Ingests one accelerometer reading (in Apple g-units and uptime seconds) from any thread.
pub fn deliver_accelerometer(x: f64, y: f64, z: f64, timestamp: f64) {
    let sample = Triple { x, y, z };
    {
        let mut hub = lock_hub();
        hub.hardware.accelerometer = true;
        hub.hardware.device_motion = true;
        hub.accelerometer = Some((sample, timestamp));
        hub.accelerometer_sequence = hub.accelerometer_sequence.wrapping_add(1);
        hub.gravity_filter = Some(match hub.gravity_filter {
            Some(previous) => Triple {
                x: GRAVITY_LOW_PASS_ALPHA * previous.x + (1.0 - GRAVITY_LOW_PASS_ALPHA) * sample.x,
                y: GRAVITY_LOW_PASS_ALPHA * previous.y + (1.0 - GRAVITY_LOW_PASS_ALPHA) * sample.y,
                z: GRAVITY_LOW_PASS_ALPHA * previous.z + (1.0 - GRAVITY_LOW_PASS_ALPHA) * sample.z,
            },
            None => sample,
        });
        hub.device_motion_sequence = hub.device_motion_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Ingests one gyroscope reading (in rad/s and uptime seconds) from any thread.
pub fn deliver_gyroscope(x: f64, y: f64, z: f64, timestamp: f64) {
    {
        let mut hub = lock_hub();
        hub.hardware.gyroscope = true;
        hub.gyroscope = Some((Triple { x, y, z }, timestamp));
        hub.gyroscope_sequence = hub.gyroscope_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Ingests one magnetometer reading (in microteslas, accuracy, and uptime seconds) from any thread.
pub fn deliver_magnetometer(x: f64, y: f64, z: f64, accuracy: i32, timestamp: f64) {
    {
        let mut hub = lock_hub();
        hub.hardware.magnetometer = true;
        hub.magnetometer = Some((
            CalibratedMagneticField {
                field: Triple { x, y, z },
                accuracy,
            },
            timestamp,
        ));
        hub.magnetometer_sequence = hub.magnetometer_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Ingests one fused attitude quaternion (`x, y, z, w` and uptime seconds) from any thread.
pub fn deliver_attitude(x: f64, y: f64, z: f64, w: f64, timestamp: f64) {
    {
        let mut hub = lock_hub();
        hub.hardware.device_motion = true;
        hub.attitude = Some((Quaternion { x, y, z, w }, timestamp));
        hub.attitude_sequence = hub.attitude_sequence.wrapping_add(1);
        hub.device_motion_sequence = hub.device_motion_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Registers `CMErrorDomain`, `CMMotionManager`, and the CoreMotion sample data classes.
pub(super) fn register(registry: &mut Registry) {
    registry.data(MOTION_ERROR_DOMAIN, leak(string::make(MOTION_ERROR_DOMAIN)));
    register_sample_classes();
    manager::register_manager();
}

/// Clears all motion hub samples, availability flags, and active managers between unit tests.
#[cfg(test)]
pub(super) fn reset_for_tests() {
    FLUSH_PENDING.store(false, Ordering::Release);
    let released = {
        let mut hub = lock_hub();
        let mut released = ReleasedResources::new();
        for (_, mut manager) in hub.managers.drain() {
            released.take_channel(&mut manager.accelerometer);
            released.take_channel(&mut manager.gyroscope);
            released.take_channel(&mut manager.magnetometer);
            released.take_channel(&mut manager.device_motion);
        }
        *hub = MotionHub::default();
        released
    };
    released.release_all();
    views::reset_accelerometer_for_tests();
    views::reset_orientation_for_tests();
}

pub(super) fn lock_hub() -> std::sync::MutexGuard<'static, MotionHub> {
    HUB.get_or_init(|| Mutex::new(MotionHub::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn schedule_flush() {
    if !FLUSH_PENDING.swap(true, Ordering::AcqRel) {
        run_loop::post(run_loop::Work::Native(Box::new(flush_on_main_thread)));
    }
}

pub(super) fn channel_sequence_and_timestamp(hub: &MotionHub, kind: SensorChannel) -> Option<(u64, f64)> {
    match kind {
        SensorChannel::Accelerometer => hub
            .accelerometer
            .map(|(_, timestamp)| (hub.accelerometer_sequence, timestamp)),
        SensorChannel::Gyroscope => hub.gyroscope.map(|(_, timestamp)| (hub.gyroscope_sequence, timestamp)),
        SensorChannel::Magnetometer => hub
            .magnetometer
            .map(|(_, timestamp)| (hub.magnetometer_sequence, timestamp)),
        SensorChannel::DeviceMotion => (hub.device_motion_sequence > 0).then(|| {
            let timestamp = hub
                .accelerometer
                .map(|(_, stamp)| stamp)
                .or_else(|| hub.attitude.map(|(_, stamp)| stamp))
                .unwrap_or(0.0);
            (hub.device_motion_sequence, timestamp)
        }),
    }
}

pub(super) fn build_channel_sample(hub: &MotionHub, kind: SensorChannel) -> Option<(Id, u64, f64)> {
    match kind {
        SensorChannel::Accelerometer => hub.accelerometer.map(|(sample, timestamp)| {
            (
                make_accelerometer_data(sample, timestamp),
                hub.accelerometer_sequence,
                timestamp,
            )
        }),
        SensorChannel::Gyroscope => hub.gyroscope.map(|(sample, timestamp)| {
            (
                make_gyroscope_data(sample, timestamp),
                hub.gyroscope_sequence,
                timestamp,
            )
        }),
        SensorChannel::Magnetometer => hub.magnetometer.map(|(calibrated, timestamp)| {
            (
                make_magnetometer_data(calibrated.field, timestamp),
                hub.magnetometer_sequence,
                timestamp,
            )
        }),
        SensorChannel::DeviceMotion => {
            if hub.device_motion_sequence == 0 {
                return None;
            }
            let timestamp = hub
                .accelerometer
                .map(|(_, stamp)| stamp)
                .or_else(|| hub.attitude.map(|(_, stamp)| stamp))
                .or_else(|| hub.gyroscope.map(|(_, stamp)| stamp))
                .unwrap_or(0.0);
            let attitude = current_attitude_state(hub);
            let gravity = current_gravity(hub);
            let user_acceleration = match hub.accelerometer {
                Some((sample, _)) => Triple {
                    x: sample.x - gravity.x,
                    y: sample.y - gravity.y,
                    z: sample.z - gravity.z,
                },
                None => Triple::default(),
            };
            let rotation_rate = hub.gyroscope.map_or_else(Triple::default, |(sample, _)| sample);
            let magnetic_field = hub
                .magnetometer
                .map_or_else(CalibratedMagneticField::default, |(field, _)| field);
            let heading = heading_from_attitude(&attitude, hub.hardware.magnetometer && hub.attitude.is_some());
            Some((
                make_device_motion(
                    attitude,
                    rotation_rate,
                    gravity,
                    user_acceleration,
                    magnetic_field,
                    heading,
                    timestamp,
                ),
                hub.device_motion_sequence,
                timestamp,
            ))
        }
    }
}

/// Flushes coalesced sensor updates on the main thread to UIKit and active `CMMotionManager` handlers.
fn flush_on_main_thread() {
    FLUSH_PENDING.store(false, Ordering::Release);

    let (uikit_sample, orientation_gravity, deliveries) = {
        let mut hub = lock_hub();
        let uikit_sample = if hub.accelerometer_sequence != hub.last_uikit_accelerometer_sequence {
            hub.last_uikit_accelerometer_sequence = hub.accelerometer_sequence;
            hub.accelerometer.map(|(sample, timestamp)| {
                let gravity = current_gravity(&hub);
                let delta_x = sample.x - gravity.x;
                let delta_y = sample.y - gravity.y;
                let delta_z = sample.z - gravity.z;
                let user_magnitude = (delta_x * delta_x + delta_y * delta_y + delta_z * delta_z).sqrt();
                (sample, timestamp, user_magnitude)
            })
        } else {
            None
        };

        let orientation_sequence = hub.accelerometer_sequence.wrapping_add(hub.attitude_sequence);
        let orientation_gravity = if orientation_sequence != hub.last_device_orientation_sequence {
            hub.last_device_orientation_sequence = orientation_sequence;
            orientation_gravity_vector(&hub)
        } else {
            None
        };

        let deliveries = collect_pending_deliveries(&mut hub);
        (uikit_sample, orientation_gravity, deliveries)
    };

    let pool = counted::pool_push();
    if let Some((sample, timestamp, user_magnitude)) = uikit_sample {
        views::deliver_accelerometer_sample(sample.x, sample.y, sample.z, timestamp, user_magnitude);
    }
    if let Some(gravity) = orientation_gravity {
        views::update_orientation_from_gravity(gravity.x, gravity.y, gravity.z);
    }
    for delivery in deliveries {
        dispatch_delivery(delivery);
    }
    counted::pool_pop(pool);
}

fn orientation_gravity_vector(hub: &MotionHub) -> Option<Triple> {
    if let Some((quaternion, _)) = hub.attitude {
        return Some(gravity_from_quaternion(quaternion));
    }
    hub.accelerometer.map(|(sample, _)| sample)
}

fn current_gravity(hub: &MotionHub) -> Triple {
    if let Some((quaternion, _)) = hub.attitude {
        gravity_from_quaternion(quaternion)
    } else if let Some(filtered) = hub.gravity_filter {
        filtered
    } else if let Some((sample, _)) = hub.accelerometer {
        sample
    } else {
        Triple::default()
    }
}

fn current_attitude_state(hub: &MotionHub) -> AttitudeState {
    if let Some((quaternion, _)) = hub.attitude {
        attitude_from_quaternion(quaternion)
    } else {
        attitude_from_gravity(current_gravity(hub))
    }
}

fn effective_interval(configured: f64) -> f64 {
    if configured <= 0.0 {
        DEFAULT_UPDATE_INTERVAL
    } else {
        configured.max(MINIMUM_UPDATE_INTERVAL)
    }
}

fn collect_pending_deliveries(hub: &mut MotionHub) -> Vec<PendingDelivery> {
    let mut deliveries = Vec::new();
    let manager_ids: Vec<Id> = hub.managers.keys().copied().collect();
    for manager_id in manager_ids {
        for kind in [
            SensorChannel::Accelerometer,
            SensorChannel::Gyroscope,
            SensorChannel::Magnetometer,
            SensorChannel::DeviceMotion,
        ] {
            let Some((sequence, timestamp)) = channel_sequence_and_timestamp(hub, kind) else {
                continue;
            };
            let should_send = hub.managers.get(&manager_id).is_some_and(|manager| {
                let channel = manager.channel(kind);
                if !channel.active || channel.handler == 0 || channel.last_delivered_sequence == sequence {
                    return false;
                }
                match channel.last_delivered_timestamp {
                    Some(previous) if timestamp >= previous => {
                        timestamp - previous >= effective_interval(channel.update_interval)
                    }
                    _ => true,
                }
            });
            if !should_send {
                continue;
            }
            let Some((sample, built_sequence, built_timestamp)) = build_channel_sample(hub, kind) else {
                continue;
            };
            let Some(manager) = hub.managers.get_mut(&manager_id) else {
                counted::release(sample);
                continue;
            };
            let channel = manager.channel_mut(kind);
            channel.last_delivered_sequence = built_sequence;
            channel.last_delivered_timestamp = Some(built_timestamp);
            let handler = block_copy(channel.handler as *mut BlockHeader) as usize;
            let queue = channel.queue;
            if queue != 0 {
                counted::retain(queue);
            }
            deliveries.push(PendingDelivery { queue, handler, sample });
        }
    }
    deliveries
}

fn dispatch_delivery(delivery: PendingDelivery) {
    let queues_class = runtime::class_named("NSOperationQueue");
    let main_queue = if queues_class != 0 {
        runtime::send(queues_class, "mainQueue", &[])
    } else {
        0
    };
    if delivery.queue == 0 || delivery.queue == main_queue {
        invoke_motion_handler(delivery.handler, delivery.sample);
    } else {
        let mut block = QueuedMotionDelivery {
            header: BlockHeader {
                isa: 0,
                flags: BLOCK_HAS_COPY_DISPOSE,
                reserved: 0,
                invoke: run_queued_motion as usize,
                descriptor: &QUEUED_MOTION_DESCRIPTOR as *const BlockDescriptor as *const [usize; 4],
            },
            handler: delivery.handler,
            sample: delivery.sample,
        };
        runtime::send(
            delivery.queue,
            "addOperationWithBlock:",
            &[&mut block as *mut QueuedMotionDelivery as usize],
        );
    }
    block_release(delivery.handler as *mut BlockHeader);
    counted::release(delivery.sample);
    if delivery.queue != 0 {
        counted::release(delivery.queue);
    }
}

fn invoke_motion_handler(handler: usize, sample: Id) {
    if handler == 0 {
        return;
    }
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    let callback: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
    callback(handler, sample, 0);
}

extern "C" fn copy_queued_motion(destination: *mut BlockHeader, source: *const BlockHeader) {
    unsafe {
        let source = &*(source as *const QueuedMotionDelivery);
        let destination = &mut *(destination as *mut QueuedMotionDelivery);
        destination.handler = block_copy(source.handler as *mut BlockHeader) as usize;
        destination.sample = counted::retain(source.sample);
    }
}

extern "C" fn dispose_queued_motion(block: *mut BlockHeader) {
    unsafe {
        let delivery = &*(block as *const QueuedMotionDelivery);
        block_release(delivery.handler as *mut BlockHeader);
        counted::release(delivery.sample);
    }
}

extern "C" fn run_queued_motion(block: usize) {
    let delivery = unsafe { &*(block as *const QueuedMotionDelivery) };
    let pool = counted::pool_push();
    invoke_motion_handler(delivery.handler, delivery.sample);
    counted::pool_pop(pool);
}

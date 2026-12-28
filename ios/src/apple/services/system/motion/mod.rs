//! Shared motion-sensor hub bridging hardware readings into CoreMotion, `UIAccelerometer`, and `UIDevice`.
//!
//! Used by `super::register`, `crate::loader::android` (receiving live Android hardware sensor
//! readings via JNI), and `motion_tests`. Coalesces high-rate sensor events onto the main run loop
//! and dispatches active `CMMotionManager` handlers onto their target `NSOperationQueue`.
//!
//! Uses sibling `attitude`, `dispatch`, `manager`, and `samples`, `crate::apple::core_data::{run_loop,
//! string}`, `crate::apple::screens::views`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, timing/queue constants, hub state types, public
//! hardware ingestion and registration API, and main-thread sensor flush helpers.

mod altimeter;
mod answers;
mod attitude;
mod dispatch;
mod history;
mod manager;
mod phone;
mod records;
mod samples;
mod started;
mod without_phone;

#[cfg(feature = "own_tests")]
mod motion_tests;
#[cfg(feature = "own_tests")]
pub(crate) use motion_tests::MOTION_TEST_LOCK;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use attitude::{
    attitude_for_reference_frame, attitude_from_gravity, attitude_from_quaternion, gravity_from_quaternion,
    heading_for_reference_frame, turned, turned_attitude, turned_heading, AttitudeState, CalibratedMagneticField,
    Quaternion, Triple, REFERENCE_FRAME_ARBITRARY_VERTICAL, REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL,
};
use dispatch::{dispatch_delivery, PendingDelivery};
use samples::{
    make_accelerometer_data, make_device_motion, make_gyroscope_data, make_magnetometer_data, register_sample_classes,
};

use crate::apple::core_data::{run_loop, string};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const MOTION_ERROR_DOMAIN: &str = "CMErrorDomain";
const DEFAULT_UPDATE_INTERVAL: f64 = 1.0 / 60.0;
const MINIMUM_UPDATE_INTERVAL: f64 = 1.0 / 100.0;
/// Low-pass filter weight separating sustained gravity from quick user motion when no rotation vector exists.
const GRAVITY_LOW_PASS_ALPHA: f64 = 0.8;
/// The attitudes kept for `attitude_near`: a good half second of them.
const KEPT_ATTITUDES: usize = 64;
/// Maximum queued CoreMotion handler operations allowed per channel so suspended queues stay bounded.
const MAX_IN_FLIGHT_DELIVERIES: usize = 2;

#[derive(Clone, Copy, Default)]
pub(super) struct HardwareAvailability {
    pub(super) accelerometer: bool,
    pub(super) gyroscope: bool,
    pub(super) magnetometer: bool,
    pub(super) device_motion: bool,
    pub(super) magnetic_attitude: bool,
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
    pub(super) generation: u64,
    pub(super) in_flight: usize,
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
    pub(super) initial_yaw_offset: Option<f64>,
    pub(super) shows_device_movement_display: bool,
    /// How the view that device motion is told for is turned from upright, in quarter turns.
    pub(super) anchor_turns: u8,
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
    game_attitude: Option<(Quaternion, f64)>,
    magnetic_attitude: Option<(Quaternion, f64)>,
    attitude_sequence: u64,
    /// The attitudes just past, oldest first: the quaternion, whether it knows north, and when.
    recent_attitudes: VecDeque<(Quaternion, bool, f64)>,
    gravity_filter: Option<Triple>,
    pending_shake_peak: Option<(f64, f64)>,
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
        channel.generation = channel.generation.wrapping_add(1);
        channel.in_flight = 0;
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

static HUB: OnceLock<Mutex<MotionHub>> = OnceLock::new();
static FLUSH_PENDING: AtomicBool = AtomicBool::new(false);

/// Records which hardware motion sensors exist on the host device.
pub fn set_hardware_availability(
    accelerometer: bool,
    gyroscope: bool,
    magnetometer: bool,
    device_motion: bool,
    magnetic_attitude: bool,
) {
    let mut hub = lock_hub();
    hub.hardware = HardwareAvailability {
        accelerometer,
        gyroscope,
        magnetometer,
        device_motion,
        magnetic_attitude,
    };
}

/// Ingests one accelerometer reading (in Apple g-units and monotonic seconds) from any thread.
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
        let gravity = current_gravity(&hub);
        let delta_x = sample.x - gravity.x;
        let delta_y = sample.y - gravity.y;
        let delta_z = sample.z - gravity.z;
        let user_magnitude = (delta_x * delta_x + delta_y * delta_y + delta_z * delta_z).sqrt();
        hub.pending_shake_peak = Some(match hub.pending_shake_peak {
            Some((peak_magnitude, peak_timestamp)) if peak_magnitude >= user_magnitude => {
                (peak_magnitude, peak_timestamp)
            }
            _ => (user_magnitude, timestamp),
        });
        hub.device_motion_sequence = hub.device_motion_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Ingests one gyroscope reading (in rad/s and monotonic seconds) from any thread.
pub fn deliver_gyroscope(x: f64, y: f64, z: f64, timestamp: f64) {
    {
        let mut hub = lock_hub();
        hub.hardware.gyroscope = true;
        hub.gyroscope = Some((Triple { x, y, z }, timestamp));
        hub.gyroscope_sequence = hub.gyroscope_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Ingests one magnetometer reading (in microteslas, accuracy, and monotonic seconds) from any thread.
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

/// Ingests one fused attitude quaternion (`x, y, z, w`, magnetic flag, and monotonic seconds).
pub fn deliver_attitude(x: f64, y: f64, z: f64, w: f64, magnetic: bool, timestamp: f64) {
    {
        let mut hub = lock_hub();
        hub.hardware.device_motion = true;
        if magnetic {
            hub.hardware.magnetic_attitude = true;
            hub.magnetic_attitude = Some((Quaternion { x, y, z, w }, timestamp));
        } else {
            hub.game_attitude = Some((Quaternion { x, y, z, w }, timestamp));
        }
        if hub.recent_attitudes.len() >= KEPT_ATTITUDES {
            hub.recent_attitudes.pop_front();
        }
        hub.recent_attitudes
            .push_back((Quaternion { x, y, z, w }, magnetic, timestamp));
        hub.attitude_sequence = hub.attitude_sequence.wrapping_add(1);
        hub.device_motion_sequence = hub.device_motion_sequence.wrapping_add(1);
    }
    schedule_flush();
}

/// Whether the phone can tell which way it is turned as it turns.
pub fn has_rotation_sensor() -> bool {
    let hardware = lock_hub().hardware;
    hardware.device_motion && (hardware.gyroscope || hardware.magnetic_attitude)
}

/// The phone's attitude (`x, y, z, w`, from its own axes to east, north and up) nearest to `time`, such as
/// when a camera picture was taken. `magnetic` asks for one that knows north; the other kind stands in.
pub fn attitude_near(magnetic: bool, time: f64) -> Option<[f64; 4]> {
    let hub = lock_hub();
    let nearest = |wanted: Option<bool>| {
        hub.recent_attitudes
            .iter()
            .filter(|(_, knows_north, _)| wanted.is_none_or(|wanted| *knows_north == wanted))
            .min_by(|first, second| (first.2 - time).abs().total_cmp(&(second.2 - time).abs()))
    };
    let (quaternion, ..) = nearest(Some(magnetic)).or_else(|| nearest(None))?;
    Some([quaternion.x, quaternion.y, quaternion.z, quaternion.w])
}

/// Clears transient sensor history and cancels any active shake when the game moves to background.
pub fn on_app_paused() {
    {
        let mut hub = lock_hub();
        hub.gravity_filter = None;
        hub.recent_attitudes.clear();
        hub.pending_shake_peak = None;
        for manager in hub.managers.values_mut() {
            manager.accelerometer.last_delivered_timestamp = None;
            manager.gyroscope.last_delivered_timestamp = None;
            manager.magnetometer.last_delivered_timestamp = None;
            manager.device_motion.last_delivered_timestamp = None;
        }
    }
    run_loop::post(run_loop::Work::Native(Box::new(views::cancel_shake_for_pause)));
}

/// Registers `CMErrorDomain`, the motion, step, activity and height managers, and CoreMotion's records.
pub(super) fn register(registry: &mut Registry) {
    registry.data(MOTION_ERROR_DOMAIN, leak(string::make(MOTION_ERROR_DOMAIN)));
    register_sample_classes();
    manager::register_manager();
    altimeter::register();
    records::register();
    phone::register();
}

/// Clears all motion hub samples, availability flags, and active managers between unit tests.
#[cfg(feature = "own_tests")]
pub fn reset_for_tests() {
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
        SensorChannel::DeviceMotion => {
            (hub.device_motion_sequence > 0).then(|| (hub.device_motion_sequence, device_motion_timestamp(hub)))
        }
    }
}

pub(super) fn build_channel_sample(hub: &mut MotionHub, manager_id: Id, kind: SensorChannel) -> Option<(Id, u64, f64)> {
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
            let reference_frame = hub
                .managers
                .get(&manager_id)
                .map_or(REFERENCE_FRAME_ARBITRARY_VERTICAL, |manager| manager.reference_frame);
            let timestamp = device_motion_timestamp(hub);
            let (attitude, has_magnetic_reading) = current_attitude_state(hub, manager_id, reference_frame);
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
            let heading = heading_for_reference_frame(&attitude, reference_frame, has_magnetic_reading);
            let turns = hub.managers.get(&manager_id).map_or(0, |manager| manager.anchor_turns);
            let magnetic_field = CalibratedMagneticField {
                field: turned(magnetic_field.field, turns),
                ..magnetic_field
            };
            Some((
                make_device_motion(
                    turned_attitude(attitude, turns),
                    turned(rotation_rate, turns),
                    turned(gravity, turns),
                    turned(user_acceleration, turns),
                    magnetic_field,
                    turned_heading(heading, turns),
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

    let (uikit_sample, orientation_gravity) = {
        let mut hub = lock_hub();
        let uikit_sample = if hub.accelerometer_sequence != hub.last_uikit_accelerometer_sequence {
            hub.last_uikit_accelerometer_sequence = hub.accelerometer_sequence;
            let shake_peak = hub.pending_shake_peak.take();
            hub.accelerometer.map(|(sample, timestamp)| {
                let (peak_magnitude, peak_timestamp) = shake_peak.unwrap_or((0.0, timestamp));
                (sample, timestamp, peak_magnitude, peak_timestamp)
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
        (uikit_sample, orientation_gravity)
    };

    let pool = counted::pool_push();
    if let Some((sample, timestamp, peak_magnitude, peak_timestamp)) = uikit_sample {
        views::deliver_accelerometer_sample(sample.x, sample.y, sample.z, timestamp, peak_magnitude, peak_timestamp);
    }
    if let Some(gravity) = orientation_gravity {
        views::update_orientation_from_gravity(gravity.x, gravity.y, gravity.z);
    }

    // Collect CoreMotion deliveries after UIKit callbacks so a UIKit handler that stops or replaces
    // a CMMotionManager channel prevents stale deliveries immediately.
    let deliveries = {
        let mut hub = lock_hub();
        collect_pending_deliveries(&mut hub)
    };
    for delivery in deliveries {
        dispatch_delivery(delivery);
    }
    counted::pool_pop(pool);
}

fn latest_attitude(hub: &MotionHub) -> Option<(Quaternion, f64)> {
    match (hub.magnetic_attitude, hub.game_attitude) {
        (Some((magnetic, magnetic_time)), Some((game, game_time))) => {
            if magnetic_time >= game_time {
                Some((magnetic, magnetic_time))
            } else {
                Some((game, game_time))
            }
        }
        (Some(entry), None) | (None, Some(entry)) => Some(entry),
        (None, None) => None,
    }
}

fn device_motion_timestamp(hub: &MotionHub) -> f64 {
    match (hub.accelerometer, latest_attitude(hub)) {
        (Some((_, accelerometer_timestamp)), Some((_, attitude_timestamp))) => {
            accelerometer_timestamp.max(attitude_timestamp)
        }
        (Some((_, accelerometer_timestamp)), None) => accelerometer_timestamp,
        (None, Some((_, attitude_timestamp))) => attitude_timestamp,
        (None, None) => hub.gyroscope.map_or(0.0, |(_, timestamp)| timestamp),
    }
}

fn orientation_gravity_vector(hub: &MotionHub) -> Option<Triple> {
    if let Some((quaternion, _)) = latest_attitude(hub) {
        return Some(gravity_from_quaternion(quaternion));
    }
    hub.accelerometer.map(|(sample, _)| sample)
}

fn current_gravity(hub: &MotionHub) -> Triple {
    if let Some((quaternion, _)) = latest_attitude(hub) {
        gravity_from_quaternion(quaternion)
    } else if let Some(filtered) = hub.gravity_filter {
        filtered
    } else if let Some((sample, _)) = hub.accelerometer {
        sample
    } else {
        Triple::default()
    }
}

fn current_attitude_state(hub: &mut MotionHub, manager_id: Id, reference_frame: usize) -> (AttitudeState, bool) {
    let source = if reference_frame == REFERENCE_FRAME_ARBITRARY_VERTICAL {
        hub.game_attitude
            .map(|(quaternion, _)| (quaternion, false))
            .or_else(|| hub.magnetic_attitude.map(|(quaternion, _)| (quaternion, true)))
    } else {
        hub.magnetic_attitude
            .map(|(quaternion, _)| (quaternion, true))
            .or_else(|| hub.game_attitude.map(|(quaternion, _)| (quaternion, false)))
    };
    let Some((quaternion, magnetic)) = source else {
        return (attitude_from_gravity(current_gravity(hub)), false);
    };
    let yaw_offset = if reference_frame == REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL {
        None
    } else {
        let raw_yaw = attitude_from_quaternion(quaternion).yaw;
        hub.managers
            .get_mut(&manager_id)
            .map(|manager| *manager.initial_yaw_offset.get_or_insert(raw_yaw))
    };
    (
        attitude_for_reference_frame(quaternion, reference_frame, yaw_offset),
        magnetic,
    )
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
                if !channel.active
                    || channel.handler == 0
                    || channel.last_delivered_sequence == sequence
                    || channel.in_flight >= MAX_IN_FLIGHT_DELIVERIES
                {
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
            let Some((sample, built_sequence, built_timestamp)) = build_channel_sample(hub, manager_id, kind) else {
                continue;
            };
            let Some(manager) = hub.managers.get_mut(&manager_id) else {
                counted::release(sample);
                continue;
            };
            let channel = manager.channel_mut(kind);
            channel.last_delivered_sequence = built_sequence;
            channel.last_delivered_timestamp = Some(built_timestamp);
            let generation = channel.generation;
            let handler = block_copy(channel.handler as *mut BlockHeader) as usize;
            let queue = channel.queue;
            if queue != 0 {
                counted::retain(queue);
            }
            deliveries.push(PendingDelivery {
                manager_id,
                kind,
                generation,
                queue,
                handler,
                sample,
            });
        }
    }
    deliveries
}

pub(super) fn is_channel_generation_live(manager_id: Id, kind: SensorChannel, generation: u64) -> bool {
    lock_hub().managers.get(&manager_id).is_some_and(|manager| {
        let channel = manager.channel(kind);
        channel.active && channel.generation == generation
    })
}

pub(super) fn begin_in_flight(manager_id: Id, kind: SensorChannel, generation: u64) {
    let mut hub = lock_hub();
    if let Some(manager) = hub.managers.get_mut(&manager_id) {
        let channel = manager.channel_mut(kind);
        if channel.generation == generation {
            channel.in_flight += 1;
        }
    }
}

pub(super) fn finish_in_flight(manager_id: Id, kind: SensorChannel, generation: u64) {
    let mut hub = lock_hub();
    if let Some(manager) = hub.managers.get_mut(&manager_id) {
        let channel = manager.channel_mut(kind);
        if channel.generation == generation {
            channel.in_flight = channel.in_flight.saturating_sub(1);
        }
    }
}

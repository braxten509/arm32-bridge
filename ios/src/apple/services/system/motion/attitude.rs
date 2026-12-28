//! CoreMotion C-layout vector/matrix types, attitude math, and the `CMAttitude` class.
//!
//! Used by `super::{mod, samples, motion_tests}` to compute Euler angles, quaternions, rotation
//! matrices, gravity separation, reference-frame transforms, and `multiplyByInverseOfAttitude:`.
//!
//! Uses `crate::apple::shared::{counted, object}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout/matrix/frame constants, C-layout value structs and `AttitudeState`,
//! pure attitude math helpers, `register_attitude` and `make_attitude`, private math helpers, and
//! `CMAttitude` Objective-C methods.

use std::sync::{Mutex, OnceLock};

use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const SAMPLE_INSTANCE_SIZE: usize = 16;
pub(super) const PAYLOAD_OFFSET: usize = 8;
pub(super) const DEFAULT_RETAIN_COUNT: usize = 1;
/// `CMMagneticFieldCalibrationAccuracyUncalibrated`.
pub(super) const MAGNETIC_ACCURACY_UNCALIBRATED: i32 = -1;
pub(super) const UNAVAILABLE_HEADING: f64 = -1.0;

pub(super) const REFERENCE_FRAME_NONE: usize = 0;
/// `CMAttitudeReferenceFrameXArbitraryZVertical`.
pub(super) const REFERENCE_FRAME_ARBITRARY_VERTICAL: usize = 1;
/// `CMAttitudeReferenceFrameXArbitraryCorrectedZVertical`.
pub(super) const REFERENCE_FRAME_CORRECTED_VERTICAL: usize = 1 << 1;
/// `CMAttitudeReferenceFrameXMagneticNorthZVertical`.
pub(super) const REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL: usize = 1 << 2;

const ROW_ONE_COLUMN_ONE: usize = 0;
const ROW_ONE_COLUMN_TWO: usize = 1;
const ROW_TWO_COLUMN_ONE: usize = 3;
const ROW_TWO_COLUMN_TWO: usize = 4;
const ROW_THREE_COLUMN_ONE: usize = 6;
const ROW_THREE_COLUMN_TWO: usize = 7;
const ROW_THREE_COLUMN_THREE: usize = 8;

/// Cosine-pitch threshold below which Z-X-Y Euler extraction uses gimbal-lock yaw fallback.
const GIMBAL_LOCK_COSINE_EPSILON: f64 = 1e-6;
/// Minimum vector norm accepted when normalizing a quaternion or gravity vector.
const MINIMUM_NORM_EPSILON: f64 = 1e-12;
const FULL_CIRCLE_DEGREES: f64 = 360.0;
const QUARTER_TURN_DEGREES: f64 = 90.0;
/// `sin(45 deg) == cos(45 deg)`, used for the -90-degree Z rotation converting ENU to NWU.
const QUARTER_TURN_COMPONENT: f64 = std::f64::consts::FRAC_1_SQRT_2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Triple {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) z: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Quaternion {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) z: f64,
    pub(super) w: f64,
}

impl Default for Quaternion {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RotationMatrix {
    pub(super) entries: [f64; 9],
}

impl Default for RotationMatrix {
    fn default() -> Self {
        Self {
            entries: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CalibratedMagneticField {
    pub(super) field: Triple,
    pub(super) accuracy: i32,
}

impl Default for CalibratedMagneticField {
    fn default() -> Self {
        Self {
            field: Triple::default(),
            accuracy: MAGNETIC_ACCURACY_UNCALIBRATED,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AttitudeState {
    pub(super) roll: f64,
    pub(super) pitch: f64,
    pub(super) yaw: f64,
    pub(super) quaternion: Quaternion,
    pub(super) rotation_matrix: RotationMatrix,
}

static ATTITUDE_CLASS: OnceLock<Class> = OnceLock::new();

/// Computes a full `AttitudeState` (Euler angles, quaternion, and rotation matrix) from a quaternion.
pub(super) fn attitude_from_quaternion(raw: Quaternion) -> AttitudeState {
    let quaternion = normalize_quaternion(raw);
    let rotation_matrix = rotation_matrix_from_quaternion(quaternion);
    let entries = rotation_matrix.entries;
    let sine_pitch = entries[ROW_THREE_COLUMN_TWO].clamp(-1.0, 1.0);
    let pitch = sine_pitch.asin();
    let cosine_pitch = pitch.cos();
    let (roll, yaw) = if cosine_pitch.abs() > GIMBAL_LOCK_COSINE_EPSILON {
        (
            (-entries[ROW_THREE_COLUMN_ONE]).atan2(entries[ROW_THREE_COLUMN_THREE]),
            (-entries[ROW_ONE_COLUMN_TWO]).atan2(entries[ROW_TWO_COLUMN_TWO]),
        )
    } else {
        (0.0, entries[ROW_TWO_COLUMN_ONE].atan2(entries[ROW_ONE_COLUMN_ONE]))
    };
    AttitudeState {
        roll,
        pitch,
        yaw,
        quaternion,
        rotation_matrix,
    }
}

/// Converts an Android ENU rotation-vector quaternion into the requested Apple reference frame.
///
/// Android's `TYPE_ROTATION_VECTOR` uses East-North-Up (+Y North), whereas Apple's
/// `CMAttitudeReferenceFrameXMagneticNorthZVertical` uses North-West-Up (+X North), which differs
/// by a -90 degree rotation around +Z. Arbitrary frames zero horizontal yaw against `yaw_offset`.
pub(super) fn attitude_for_reference_frame(
    raw: Quaternion,
    reference_frame: usize,
    yaw_offset: Option<f64>,
) -> AttitudeState {
    let normalized = normalize_quaternion(raw);
    if reference_frame == REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL {
        let east_north_up_to_north_west_up = Quaternion {
            x: 0.0,
            y: 0.0,
            z: -QUARTER_TURN_COMPONENT,
            w: QUARTER_TURN_COMPONENT,
        };
        attitude_from_quaternion(multiply_quaternions(east_north_up_to_north_west_up, normalized))
    } else if let Some(offset) = yaw_offset {
        let half_angle = -offset * 0.5;
        let yaw_rotation = Quaternion {
            x: 0.0,
            y: 0.0,
            z: half_angle.sin(),
            w: half_angle.cos(),
        };
        attitude_from_quaternion(multiply_quaternions(yaw_rotation, normalized))
    } else {
        attitude_from_quaternion(normalized)
    }
}

/// Computes a gravity-only `AttitudeState` (`yaw = 0`) when no fused rotation vector is present.
pub(super) fn attitude_from_gravity(gravity: Triple) -> AttitudeState {
    let norm = (gravity.x * gravity.x + gravity.y * gravity.y + gravity.z * gravity.z).sqrt();
    if norm < MINIMUM_NORM_EPSILON {
        return AttitudeState::default();
    }
    let normalized_x = gravity.x / norm;
    let normalized_y = gravity.y / norm;
    let normalized_z = gravity.z / norm;
    let pitch = (-normalized_y).clamp(-1.0, 1.0).asin();
    let roll = normalized_x.atan2(-normalized_z);
    let half_pitch = pitch * 0.5;
    let half_roll = roll * 0.5;
    let pitch_quaternion = Quaternion {
        x: half_pitch.sin(),
        y: 0.0,
        z: 0.0,
        w: half_pitch.cos(),
    };
    let roll_quaternion = Quaternion {
        x: 0.0,
        y: half_roll.sin(),
        z: 0.0,
        w: half_roll.cos(),
    };
    attitude_from_quaternion(multiply_quaternions(pitch_quaternion, roll_quaternion))
}

/// Computes the unit gravity vector in Apple device coordinates from an Earth-to-device quaternion.
pub(super) fn gravity_from_quaternion(raw: Quaternion) -> Triple {
    let entries = rotation_matrix_from_quaternion(normalize_quaternion(raw)).entries;
    Triple {
        x: -entries[ROW_THREE_COLUMN_ONE],
        y: -entries[ROW_THREE_COLUMN_TWO],
        z: -entries[ROW_THREE_COLUMN_THREE],
    }
}

/// Computes `CMDeviceMotion.heading` matching Apple's reference-frame contract.
///
/// Arbitrary frames always report `-1.0`; magnetic-north frames with a calibrated magnetic
/// rotation vector report heading in `[0, 360)` degrees clockwise from Magnetic North.
pub(super) fn heading_for_reference_frame(
    attitude: &AttitudeState,
    reference_frame: usize,
    has_magnetic_reading: bool,
) -> f64 {
    if reference_frame != REFERENCE_FRAME_MAGNETIC_NORTH_VERTICAL || !has_magnetic_reading {
        return UNAVAILABLE_HEADING;
    }
    (-(attitude.yaw.to_degrees() + QUARTER_TURN_DEGREES)).rem_euclid(FULL_CIRCLE_DEGREES)
}

// A view turned a quarter turn at a time: its right and top are other edges of the phone. One turn is
// the screen turned so that the phone's right edge is up, two is upside down, three the left edge up.

/// `vector` of the phone, as a view turned by `turns` tells it.
pub(super) fn turned(vector: Triple, turns: u8) -> Triple {
    let (x, y) = match turns {
        1 => (-vector.y, vector.x),
        2 => (-vector.x, -vector.y),
        3 => (vector.y, -vector.x),
        _ => (vector.x, vector.y),
    };
    Triple { x, y, z: vector.z }
}

/// The attitude of the turned view's axes, where `state` is that of the phone's.
pub(super) fn turned_attitude(state: AttitudeState, turns: u8) -> AttitudeState {
    if turns == 0 {
        return state;
    }
    let half = -(f64::from(turns) * QUARTER_TURN_DEGREES).to_radians() / 2.0;
    let turn = Quaternion {
        x: 0.0,
        y: 0.0,
        z: half.sin(),
        w: half.cos(),
    };
    attitude_from_quaternion(multiply_quaternions(state.quaternion, turn))
}

/// The heading of the turned view's top, in degrees; a heading that is not known stays so.
pub(super) fn turned_heading(heading: f64, turns: u8) -> f64 {
    if heading < 0.0 {
        return heading;
    }
    (heading + f64::from(turns) * QUARTER_TURN_DEGREES).rem_euclid(FULL_CIRCLE_DEGREES)
}

/// Registers the reference-counted `CMAttitude` Objective-C class and its methods.
pub(super) fn register_attitude() {
    let attitude = define_class("CMAttitude", "NSObject", SAMPLE_INSTANCE_SIZE);
    counted::count_class(attitude);
    let _ = ATTITUDE_CLASS.set(attitude);
    class_methods(
        attitude,
        &[
            ("alloc", attitude_alloc as usize),
            ("allocWithZone:", attitude_alloc_with_zone as usize),
        ],
    );
    methods(
        attitude,
        &[
            ("retain", attitude_retain as usize),
            ("release", attitude_release as usize),
            ("autorelease", attitude_autorelease as usize),
            ("retainCount", attitude_retain_count as usize),
            ("dealloc", attitude_dealloc as usize),
            ("copyWithZone:", attitude_copy as usize),
            ("roll", attitude_roll as usize),
            ("pitch", attitude_pitch as usize),
            ("yaw", attitude_yaw as usize),
            ("quaternion", attitude_quaternion as usize),
            ("rotationMatrix", attitude_rotation_matrix as usize),
            ("multiplyByInverseOfAttitude:", attitude_multiply_inverse as usize),
        ],
    );
}

/// Allocates a `+1` tracked `CMAttitude` initialized to `state`.
pub(super) fn make_attitude(state: AttitudeState) -> Id {
    let class = *ATTITUDE_CLASS
        .get()
        .expect("CMAttitude must be registered before creating attitudes");
    alloc_attitude_with(class, state)
}

/// Reads the current `AttitudeState` stored inside `object`, or identity if `nil` or empty.
pub(super) fn read_attitude_state(object: Id) -> AttitudeState {
    if object == 0 {
        return AttitudeState::default();
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const Mutex<AttitudeState>) };
    if pointer.is_null() {
        AttitudeState::default()
    } else {
        *unsafe { &*pointer }
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn alloc_attitude_with(class: Class, state: AttitudeState) -> Id {
    let object = runtime::alloc_instance(class);
    if ATTITUDE_CLASS.get().copied() == Some(class) {
        counted::track(object, drop_attitude_state);
    }
    let boxed = Box::into_raw(Box::new(Mutex::new(state))) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = boxed };
    object
}

fn drop_attitude_state(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut Mutex<AttitudeState>;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        unsafe { drop(Box::from_raw(pointer)) };
    }
    runtime::object_finished(object);
}

fn normalize_quaternion(raw: Quaternion) -> Quaternion {
    let norm = (raw.x * raw.x + raw.y * raw.y + raw.z * raw.z + raw.w * raw.w).sqrt();
    if norm < MINIMUM_NORM_EPSILON {
        Quaternion::default()
    } else {
        Quaternion {
            x: raw.x / norm,
            y: raw.y / norm,
            z: raw.z / norm,
            w: raw.w / norm,
        }
    }
}

fn multiply_quaternions(left: Quaternion, right: Quaternion) -> Quaternion {
    Quaternion {
        x: left.w * right.x + left.x * right.w + left.y * right.z - left.z * right.y,
        y: left.w * right.y - left.x * right.z + left.y * right.w + left.z * right.x,
        z: left.w * right.z + left.x * right.y - left.y * right.x + left.z * right.w,
        w: left.w * right.w - left.x * right.x - left.y * right.y - left.z * right.z,
    }
}

fn conjugate_quaternion(quaternion: Quaternion) -> Quaternion {
    Quaternion {
        x: -quaternion.x,
        y: -quaternion.y,
        z: -quaternion.z,
        w: quaternion.w,
    }
}

fn rotation_matrix_from_quaternion(quaternion: Quaternion) -> RotationMatrix {
    let x_squared = quaternion.x * quaternion.x;
    let y_squared = quaternion.y * quaternion.y;
    let z_squared = quaternion.z * quaternion.z;
    let x_times_y = quaternion.x * quaternion.y;
    let x_times_z = quaternion.x * quaternion.z;
    let y_times_z = quaternion.y * quaternion.z;
    let w_times_x = quaternion.w * quaternion.x;
    let w_times_y = quaternion.w * quaternion.y;
    let w_times_z = quaternion.w * quaternion.z;
    RotationMatrix {
        entries: [
            1.0 - 2.0 * (y_squared + z_squared),
            2.0 * (x_times_y - w_times_z),
            2.0 * (x_times_z + w_times_y),
            2.0 * (x_times_y + w_times_z),
            1.0 - 2.0 * (x_squared + z_squared),
            2.0 * (y_times_z - w_times_x),
            2.0 * (x_times_z - w_times_y),
            2.0 * (y_times_z + w_times_x),
            1.0 - 2.0 * (x_squared + y_squared),
        ],
    }
}

extern "C" fn attitude_alloc(class: Class, _selector: Sel) -> Id {
    alloc_attitude_with(class, AttitudeState::default())
}

extern "C" fn attitude_alloc_with_zone(class: Class, _selector: Sel, _zone: usize) -> Id {
    alloc_attitude_with(class, AttitudeState::default())
}

extern "C" fn attitude_retain(this: Id, _selector: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn attitude_release(this: Id, _selector: Sel) {
    counted::root_release(this);
}

extern "C" fn attitude_autorelease(this: Id, _selector: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn attitude_retain_count(this: Id, _selector: Sel) -> usize {
    counted::count(this).unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn attitude_dealloc(this: Id, _selector: Sel) {
    if !counted::is_tracked(this) {
        drop_attitude_state(this);
    }
}

extern "C" fn attitude_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    make_attitude(read_attitude_state(this))
}

extern "C" fn attitude_roll(this: Id, _selector: Sel) -> f64 {
    read_attitude_state(this).roll
}

extern "C" fn attitude_pitch(this: Id, _selector: Sel) -> f64 {
    read_attitude_state(this).pitch
}

extern "C" fn attitude_yaw(this: Id, _selector: Sel) -> f64 {
    read_attitude_state(this).yaw
}

extern "C" fn attitude_quaternion(this: Id, _selector: Sel) -> Quaternion {
    read_attitude_state(this).quaternion
}

extern "C" fn attitude_rotation_matrix(this: Id, _selector: Sel) -> RotationMatrix {
    read_attitude_state(this).rotation_matrix
}

/// `-[CMAttitude multiplyByInverseOfAttitude:]`: replaces `self` with `reference^-1 * self`.
extern "C" fn attitude_multiply_inverse(this: Id, _selector: Sel, reference: Id) {
    if this == 0 || reference == 0 {
        return;
    }
    let reference_quaternion = read_attitude_state(reference).quaternion;
    let current_quaternion = read_attitude_state(this).quaternion;
    let relative = multiply_quaternions(conjugate_quaternion(reference_quaternion), current_quaternion);
    let updated = attitude_from_quaternion(relative);
    let pointer = unsafe { *((this + PAYLOAD_OFFSET) as *const *const Mutex<AttitudeState>) };
    if !pointer.is_null() {
        *unsafe { &*pointer }
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = updated;
    }
}

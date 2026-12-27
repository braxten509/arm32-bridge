//! ModelIO time-sampled animated values, animated arrays, and `MDLMatrix4x4Array`.
//!
//! Used by `super::{transforms, asset, register}` to store and interpolate scalar, vector, quaternion,
//! matrix and skeleton joint tracks over time. Uses `super`, `apple::core_data`, `apple::shared` and the runtime.
//!
//! Main parts, in order: data precision constants, `TrackState` and interpolation math, `register`,
//! internal track helpers for `transforms`, and Objective-C method handlers.

use std::arch::aarch64::{float32x2_t, float32x4_t, float64x2_t};

use super::{
    alloc_model, define_model_class, double4x4_to_float, float4x4_to_double, from_double2, from_double4, from_float2,
    from_float3, from_float4, from_float4x4, to_double2, to_double4, to_float2, to_float3, to_float4, to_float4x4,
    Double4, Double4x4, Float4x4, PerObject, IDENTITY_DOUBLE4X4,
};
use crate::apple::core_data::collections;
use crate::apple::shared::object::methods;
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Id, Sel};

mod tracks;
use tracks::*;
mod arrays;
use arrays::*;

/// `MDLDataPrecision`: undefined = 0, float = 1, double = 2.
const PRECISION_UNDEFINED: usize = 0;
const PRECISION_FLOAT: usize = 1;
const PRECISION_DOUBLE: usize = 2;

/// `MDLAnimatedValueInterpolation`: constant = 0, linear = 1.
const INTERPOLATION_CONSTANT: usize = 0;
const INTERPOLATION_LINEAR: usize = 1;

/// One time-sampled track holding `lanes` `f64` values per sample (1, 2, 3, 4, 16, or `element_count * width`).
#[derive(Clone)]
struct TrackState {
    times: Vec<f64>,
    samples: Vec<Vec<f64>>,
    precision: usize,
    interpolation: usize,
    element_count: usize,
    is_quaternion: bool,
}

impl Default for TrackState {
    fn default() -> Self {
        Self {
            times: Vec::new(),
            samples: Vec::new(),
            precision: PRECISION_UNDEFINED,
            interpolation: INTERPOLATION_LINEAR,
            element_count: 1,
            is_quaternion: false,
        }
    }
}

#[derive(Clone, Default)]
struct MatrixArrayState {
    elements: Vec<[[f64; 4]; 4]>,
    precision: usize,
}

static TRACKS: PerObject<TrackState> = PerObject::new();
static MATRIX_ARRAYS: PerObject<MatrixArrayState> = PerObject::new();

/// Registers `MDLAnimatedValue`, all 9 animated subclasses, and `MDLMatrix4x4Array`.
pub(super) fn register() {
    let base = define_model_class("MDLAnimatedValue", "NSObject", &["NSCopying"]);
    methods(
        base,
        &[
            ("isAnimated", track_is_animated as usize),
            ("precision", track_precision as usize),
            ("timeSampleCount", track_sample_count as usize),
            ("minimumTime", track_minimum_time as usize),
            ("maximumTime", track_maximum_time as usize),
            ("interpolation", track_interpolation as usize),
            ("setInterpolation:", track_set_interpolation as usize),
            ("keyTimes", track_key_times as usize),
            ("clear", track_clear as usize),
            ("getTimes:maxCount:", track_get_times as usize),
            ("copyWithZone:", track_copy as usize),
        ],
    );

    let scalar = define_model_class("MDLAnimatedScalar", "MDLAnimatedValue", &[]);
    methods(
        scalar,
        &[
            ("setFloat:atTime:", scalar_set_float as usize),
            ("setDouble:atTime:", scalar_set_double as usize),
            ("floatAtTime:", scalar_float_at as usize),
            ("doubleAtTime:", scalar_double_at as usize),
            ("resetWithFloatArray:atTimes:count:", scalar_reset_float as usize),
            ("resetWithDoubleArray:atTimes:count:", scalar_reset_double as usize),
            ("getFloatArray:maxCount:", scalar_get_float as usize),
            ("getDoubleArray:maxCount:", scalar_get_double as usize),
        ],
    );

    let vector2 = define_model_class("MDLAnimatedVector2", "MDLAnimatedValue", &[]);
    methods(
        vector2,
        &[
            ("setFloat2:atTime:", vector2_set_float as usize),
            ("setDouble2:atTime:", vector2_set_double as usize),
            ("float2AtTime:", vector2_float_at as usize),
            ("double2AtTime:", vector2_double_at as usize),
            ("resetWithFloat2Array:atTimes:count:", vector2_reset_float as usize),
            ("resetWithDouble2Array:atTimes:count:", vector2_reset_double as usize),
            ("getFloat2Array:maxCount:", vector2_get_float as usize),
            ("getDouble2Array:maxCount:", vector2_get_double as usize),
        ],
    );

    let vector3 = define_model_class("MDLAnimatedVector3", "MDLAnimatedValue", &[]);
    methods(
        vector3,
        &[
            ("setFloat3:atTime:", vector3_set_float as usize),
            ("setDouble3:atTime:", vector3_set_double as usize),
            ("float3AtTime:", vector3_float_at as usize),
            ("double3AtTime:", vector3_double_at as usize),
            ("resetWithFloat3Array:atTimes:count:", vector3_reset_float as usize),
            ("resetWithDouble3Array:atTimes:count:", vector3_reset_double as usize),
            ("getFloat3Array:maxCount:", vector3_get_float as usize),
            ("getDouble3Array:maxCount:", vector3_get_double as usize),
        ],
    );

    let vector4 = define_model_class("MDLAnimatedVector4", "MDLAnimatedValue", &[]);
    methods(
        vector4,
        &[
            ("setFloat4:atTime:", vector4_set_float as usize),
            ("setDouble4:atTime:", vector4_set_double as usize),
            ("float4AtTime:", vector4_float_at as usize),
            ("double4AtTime:", vector4_double_at as usize),
            ("resetWithFloat4Array:atTimes:count:", vector4_reset_float as usize),
            ("resetWithDouble4Array:atTimes:count:", vector4_reset_double as usize),
            ("getFloat4Array:maxCount:", vector4_get_float as usize),
            ("getDouble4Array:maxCount:", vector4_get_double as usize),
        ],
    );

    let quaternion = define_model_class("MDLAnimatedQuaternion", "MDLAnimatedValue", &[]);
    methods(
        quaternion,
        &[
            ("setFloatQuaternion:atTime:", quat_set_float as usize),
            ("setDoubleQuaternion:atTime:", quat_set_double as usize),
            ("floatQuaternionAtTime:", quat_float_at as usize),
            ("doubleQuaternionAtTime:", quat_double_at as usize),
            (
                "resetWithFloatQuaternionArray:atTimes:count:",
                quat_reset_float as usize,
            ),
            (
                "resetWithDoubleQuaternionArray:atTimes:count:",
                quat_reset_double as usize,
            ),
            ("getFloatQuaternionArray:maxCount:", quat_get_float as usize),
            ("getDoubleQuaternionArray:maxCount:", quat_get_double as usize),
        ],
    );

    let matrix = define_model_class("MDLAnimatedMatrix4x4", "MDLAnimatedValue", &[]);
    methods(
        matrix,
        &[
            ("setFloat4x4:atTime:", matrix_set_float as usize),
            ("setDouble4x4:atTime:", matrix_set_double as usize),
            ("float4x4AtTime:", gives_vectors!(matrix_float_at)),
            ("double4x4AtTime:", matrix_double_at as usize),
            ("resetWithFloat4x4Array:atTimes:count:", matrix_reset_float as usize),
            ("resetWithDouble4x4Array:atTimes:count:", matrix_reset_double as usize),
            ("getFloat4x4Array:maxCount:", matrix_get_float as usize),
            ("getDouble4x4Array:maxCount:", matrix_get_double as usize),
        ],
    );

    let scalar_array = define_model_class("MDLAnimatedScalarArray", "MDLAnimatedValue", &[]);
    methods(
        scalar_array,
        &[
            ("initWithElementCount:", array_init_count as usize),
            ("elementCount", array_element_count as usize),
            ("setFloatArray:count:atTime:", scalar_array_set_float as usize),
            ("setDoubleArray:count:atTime:", scalar_array_set_double as usize),
            ("getFloatArray:maxCount:atTime:", scalar_array_get_float_at as usize),
            ("getDoubleArray:maxCount:atTime:", scalar_array_get_double_at as usize),
            (
                "resetWithFloatArray:count:atTimes:count:",
                scalar_array_reset_float as usize,
            ),
            (
                "resetWithDoubleArray:count:atTimes:count:",
                scalar_array_reset_double as usize,
            ),
            ("getFloatArray:maxCount:", scalar_array_get_float_all as usize),
            ("getDoubleArray:maxCount:", scalar_array_get_double_all as usize),
        ],
    );

    let vector3_array = define_model_class("MDLAnimatedVector3Array", "MDLAnimatedValue", &[]);
    methods(
        vector3_array,
        &[
            ("initWithElementCount:", array_init_count as usize),
            ("elementCount", array_element_count as usize),
            ("setFloat3Array:count:atTime:", vector3_array_set_float as usize),
            ("setDouble3Array:count:atTime:", vector3_array_set_double as usize),
            ("getFloat3Array:maxCount:atTime:", vector3_array_get_float_at as usize),
            ("getDouble3Array:maxCount:atTime:", vector3_array_get_double_at as usize),
            (
                "resetWithFloat3Array:count:atTimes:count:",
                vector3_array_reset_float as usize,
            ),
            (
                "resetWithDouble3Array:count:atTimes:count:",
                vector3_array_reset_double as usize,
            ),
            ("getFloat3Array:maxCount:", vector3_array_get_float_all as usize),
            ("getDouble3Array:maxCount:", vector3_array_get_double_all as usize),
        ],
    );

    let quat_array = define_model_class("MDLAnimatedQuaternionArray", "MDLAnimatedValue", &[]);
    methods(
        quat_array,
        &[
            ("initWithElementCount:", quat_array_init_count as usize),
            ("elementCount", array_element_count as usize),
            ("setFloatQuaternionArray:count:atTime:", quat_array_set_float as usize),
            ("setDoubleQuaternionArray:count:atTime:", quat_array_set_double as usize),
            (
                "getFloatQuaternionArray:maxCount:atTime:",
                quat_array_get_float_at as usize,
            ),
            (
                "getDoubleQuaternionArray:maxCount:atTime:",
                quat_array_get_double_at as usize,
            ),
            (
                "resetWithFloatQuaternionArray:count:atTimes:count:",
                quat_array_reset_float as usize,
            ),
            (
                "resetWithDoubleQuaternionArray:count:atTimes:count:",
                quat_array_reset_double as usize,
            ),
            ("getFloatQuaternionArray:maxCount:", quat_array_get_float_all as usize),
            ("getDoubleQuaternionArray:maxCount:", quat_array_get_double_all as usize),
        ],
    );

    let matrix_array = define_model_class("MDLMatrix4x4Array", "NSObject", &["NSCopying"]);
    methods(
        matrix_array,
        &[
            ("initWithElementCount:", matrix_array_init as usize),
            ("elementCount", matrix_array_count as usize),
            ("precision", matrix_array_precision as usize),
            ("clear", matrix_array_clear as usize),
            ("setFloat4x4Array:count:", matrix_array_set_float as usize),
            ("setDouble4x4Array:count:", matrix_array_set_double as usize),
            ("getFloat4x4Array:maxCount:", matrix_array_get_float as usize),
            ("getDouble4x4Array:maxCount:", matrix_array_get_double as usize),
            ("copyWithZone:", matrix_array_copy as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        TRACKS.forget(dead);
        MATRIX_ARRAYS.forget(dead);
    });
}

/// Inserts or updates a sample at `time` keeping times strictly sorted.
fn upsert_sample(object: Id, time: f64, values: Vec<f64>, precision: usize, is_quaternion: bool) {
    TRACKS.with(object, |state| {
        state.precision = precision;
        state.is_quaternion = is_quaternion;
        match state.times.binary_search_by(|existing| existing.total_cmp(&time)) {
            Ok(slot) => state.samples[slot] = values,
            Err(slot) => {
                state.times.insert(slot, time);
                state.samples.insert(slot, values);
            }
        }
    });
}

/// Samples a track at `time` with linear or quaternion slerp interpolation.
pub(super) fn sample_track(object: Id, time: f64, default_lanes: &[f64]) -> Vec<f64> {
    TRACKS
        .read(object, |state| {
            if state.times.is_empty() {
                return default_lanes.to_vec();
            }
            if time <= state.times[0] || state.times.len() == 1 {
                return state.samples[0].clone();
            }
            let last = state.times.len() - 1;
            if time >= state.times[last] {
                return state.samples[last].clone();
            }
            let upper = state.times.partition_point(|&entry| entry <= time).min(last);
            let lower = upper.saturating_sub(1);
            if state.interpolation == INTERPOLATION_CONSTANT {
                return state.samples[lower].clone();
            }
            let span = state.times[upper] - state.times[lower];
            let fraction = if span > 0.0 {
                (time - state.times[lower]) / span
            } else {
                0.0
            };
            let first = &state.samples[lower];
            let second = &state.samples[upper];
            if state.is_quaternion && first.len() == second.len() && first.len().is_multiple_of(4) {
                let mut blended = Vec::with_capacity(first.len());
                for chunk in 0..(first.len() / 4) {
                    let base = chunk * 4;
                    let slerped = slerp_quat(
                        [first[base], first[base + 1], first[base + 2], first[base + 3]],
                        [second[base], second[base + 1], second[base + 2], second[base + 3]],
                        fraction,
                    );
                    blended.extend_from_slice(&slerped);
                }
                return blended;
            }
            first
                .iter()
                .zip(second.iter())
                .map(|(&start, &end)| start + (end - start) * fraction)
                .collect()
        })
        .unwrap_or_else(|| default_lanes.to_vec())
}

/// Returns the sorted key times of an animated value.
pub(super) fn track_times(object: Id) -> Vec<f64> {
    TRACKS.read(object, |state| state.times.clone()).unwrap_or_default()
}

/// Spherical linear interpolation for `[x, y, z, w]` quaternions.
pub(crate) fn slerp_quat(first: [f64; 4], second: [f64; 4], fraction: f64) -> [f64; 4] {
    let mut dot = first[0] * second[0] + first[1] * second[1] + first[2] * second[2] + first[3] * second[3];
    let mut target = second;
    if dot < 0.0 {
        dot = -dot;
        for lane in &mut target {
            *lane = -*lane;
        }
    }
    let result = if dot > 0.9995 {
        [
            first[0] + fraction * (target[0] - first[0]),
            first[1] + fraction * (target[1] - first[1]),
            first[2] + fraction * (target[2] - first[2]),
            first[3] + fraction * (target[3] - first[3]),
        ]
    } else {
        let angle = dot.clamp(-1.0, 1.0).acos();
        let sin_angle = angle.sin();
        let weight_first = ((1.0 - fraction) * angle).sin() / sin_angle;
        let weight_second = (fraction * angle).sin() / sin_angle;
        [
            weight_first * first[0] + weight_second * target[0],
            weight_first * first[1] + weight_second * target[1],
            weight_first * first[2] + weight_second * target[2],
            weight_first * first[3] + weight_second * target[3],
        ]
    };
    let norm = (result[0] * result[0] + result[1] * result[1] + result[2] * result[2] + result[3] * result[3]).sqrt();
    if norm > 1e-12 {
        [result[0] / norm, result[1] / norm, result[2] / norm, result[3] / norm]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn flatten_double4x4(matrix: [[f64; 4]; 4]) -> Vec<f64> {
    let mut flat = Vec::with_capacity(16);
    for column in matrix {
        flat.extend_from_slice(&column);
    }
    flat
}

fn unflatten_double4x4(flat: &[f64]) -> [[f64; 4]; 4] {
    if flat.len() < 16 {
        return IDENTITY_DOUBLE4X4;
    }
    let mut matrix = IDENTITY_DOUBLE4X4;
    for column in 0..4 {
        for row in 0..4 {
            matrix[column][row] = flat[column * 4 + row];
        }
    }
    matrix
}

// ----- Base MDLAnimatedValue handlers -----

extern "C" fn track_is_animated(this: Id, _: Sel) -> bool {
    TRACKS.read(this, |state| state.times.len() > 1).unwrap_or(false)
}

extern "C" fn track_precision(this: Id, _: Sel) -> usize {
    TRACKS
        .read(this, |state| state.precision)
        .unwrap_or(PRECISION_UNDEFINED)
}

extern "C" fn track_sample_count(this: Id, _: Sel) -> usize {
    TRACKS.read(this, |state| state.times.len()).unwrap_or(0)
}

extern "C" fn track_minimum_time(this: Id, _: Sel) -> f64 {
    TRACKS
        .read(this, |state| state.times.first().copied().unwrap_or(0.0))
        .unwrap_or(0.0)
}

extern "C" fn track_maximum_time(this: Id, _: Sel) -> f64 {
    TRACKS
        .read(this, |state| state.times.last().copied().unwrap_or(0.0))
        .unwrap_or(0.0)
}

extern "C" fn track_interpolation(this: Id, _: Sel) -> usize {
    TRACKS
        .read(this, |state| state.interpolation)
        .unwrap_or(INTERPOLATION_LINEAR)
}

extern "C" fn track_set_interpolation(this: Id, _: Sel, interpolation: usize) {
    TRACKS.with(this, |state| state.interpolation = interpolation);
}

extern "C" fn track_key_times(this: Id, _: Sel) -> Id {
    let numbers: Vec<Id> = track_times(this).into_iter().map(collections::number_float).collect();
    collections::array_autoreleased(&numbers)
}

extern "C" fn track_clear(this: Id, _: Sel) {
    TRACKS.with(this, |state| {
        state.times.clear();
        state.samples.clear();
        state.precision = PRECISION_UNDEFINED;
    });
}

extern "C" fn track_get_times(this: Id, _: Sel, out_times: *mut f64, max_count: usize) -> usize {
    if out_times.is_null() {
        return 0;
    }
    let times = track_times(this);
    let count = times.len().min(max_count);
    unsafe { std::ptr::copy_nonoverlapping(times.as_ptr(), out_times, count) };
    count
}

extern "C" fn track_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let cloned = runtime::alloc_instance(class);
    crate::apple::shared::counted::track(cloned, |_| {});
    if let Some(state) = TRACKS.read(this, Clone::clone) {
        TRACKS.set(cloned, state);
    }
    cloned
}

// ----- Scalar / Vector / Quaternion / Matrix handlers -----

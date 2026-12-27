//! The methods of `MDLTransform`.
//!
//! Used by `super` (`transforms`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;
use crate::apple::shared::vector_groups::ask_vectors;

pub(super) extern "C" fn transform_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    TRANSFORMS.set(this, TransformState::default());
    this
}

pub(super) extern "C" fn transform_init_matrix(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) -> Id {
    transform_init_matrix_resets(this, 0, first, second, third, fourth, false)
}

pub(super) extern "C" fn transform_init_matrix_resets(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    resets: bool,
) -> Id {
    transform_init(this, 0);
    let matrix = Float4x4 {
        columns: [first, second, third, fourth],
    };
    let sample = decompose_srt_matrix(float4x4_to_double(from_float4x4(matrix)));
    TRANSFORMS.set(this, TransformState::steady(sample, resets));
    this
}

pub(super) extern "C" fn transform_init_component(this: Id, _: Sel, component: Id) -> Id {
    transform_init_component_resets(this, 0, component, false)
}

pub(super) extern "C" fn transform_init_component_resets(this: Id, _: Sel, component: Id, resets: bool) -> Id {
    transform_init(this, 0);
    if component != 0 {
        let selector = runtime::sel("matrix");
        if let Some(implementation) = runtime::imp_for(component, selector) {
            // SAFETY: `matrix` takes nothing and answers a `matrix_float4x4`.
            let [first, second, third, fourth] = unsafe { ask_vectors(implementation, component, selector, 0.0) };
            return transform_init_matrix_resets(this, 0, first, second, third, fourth, resets);
        }
    }
    TRANSFORMS.with(this, |state| state.resets_transform = resets);
    this
}

pub(super) extern "C" fn transform_set_identity(this: Id, _: Sel) {
    set_steady(this, TransformSample::default());
}

/// Makes the transform the same at all times; whether it resets its parents' stays.
fn set_steady(this: Id, sample: TransformSample) {
    TRANSFORMS.with(this, |state| {
        *state = TransformState::steady(sample, state.resets_transform)
    });
}

pub(super) extern "C" fn transform_local_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    composed(sample_transform_at(this, time))
}

fn composed(sample: TransformSample) -> Float4x4 {
    let matrix = compose_srt_matrix(sample.translation, sample.rotation, sample.shear, sample.scale);
    to_float4x4(double4x4_to_float(matrix))
}

pub(super) extern "C" fn transform_matrix(this: Id, _: Sel) -> Float4x4 {
    composed(TRANSFORMS.read(this, |state| state.plain_sample()).unwrap_or_default())
}

pub(super) extern "C" fn transform_set_matrix(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    let matrix = Float4x4 {
        columns: [first, second, third, fourth],
    };
    let sample = decompose_srt_matrix(float4x4_to_double(from_float4x4(matrix)));
    set_steady(this, sample);
}

pub(super) extern "C" fn transform_set_matrix_at(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    time: f64,
) {
    let matrix = Float4x4 {
        columns: [first, second, third, fourth],
    };
    let decomposed = decompose_srt_matrix(float4x4_to_double(from_float4x4(matrix)));
    TRANSFORMS.with(this, |state| state.set_all(time, &decomposed));
}

pub(super) extern "C" fn transform_resets(this: Id, _: Sel) -> bool {
    TRANSFORMS.read(this, |state| state.resets_transform).unwrap_or(false)
}

pub(super) extern "C" fn transform_set_resets(this: Id, _: Sel, resets: bool) {
    TRANSFORMS.with(this, |state| state.resets_transform = resets);
}

pub(super) extern "C" fn transform_min_time(this: Id, _: Sel) -> f64 {
    TRANSFORMS.read(this, |state| state.time_span().0).unwrap_or(0.0)
}

pub(super) extern "C" fn transform_max_time(this: Id, _: Sel) -> f64 {
    TRANSFORMS.read(this, |state| state.time_span().1).unwrap_or(0.0)
}

pub(super) extern "C" fn transform_key_times(this: Id, _: Sel) -> Id {
    let times = TRANSFORMS.read(this, |state| state.key_times()).unwrap_or_default();
    let numbers: Vec<Id> = times.into_iter().map(collections::number_float).collect();
    collections::array_autoreleased(&numbers)
}

pub(super) extern "C" fn transform_translation_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).translation;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_translation(this: Id, _: Sel) -> float32x4_t {
    let value = TRANSFORMS
        .read(this, |state| state.translation.latest)
        .unwrap_or([0.0; 3]);
    to_float3(value.map(|side| side as f32))
}

pub(super) extern "C" fn transform_set_translation(this: Id, _: Sel, value: float32x4_t) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.translation.set(lanes));
}

pub(super) extern "C" fn transform_set_translation_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| {
        state.set_part(|state| &mut state.translation, time, lanes)
    });
}

pub(super) extern "C" fn transform_rotation_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).rotation;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_rotation(this: Id, _: Sel) -> float32x4_t {
    let value = TRANSFORMS.read(this, |state| state.rotation.latest).unwrap_or([0.0; 3]);
    to_float3(value.map(|side| side as f32))
}

pub(super) extern "C" fn transform_set_rotation(this: Id, _: Sel, value: float32x4_t) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.rotation.set(lanes));
}

pub(super) extern "C" fn transform_set_rotation_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.set_part(|state| &mut state.rotation, time, lanes));
}

pub(super) extern "C" fn transform_scale_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).scale;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_scale(this: Id, _: Sel) -> float32x4_t {
    let value = TRANSFORMS.read(this, |state| state.scale.latest).unwrap_or([1.0; 3]);
    to_float3(value.map(|side| side as f32))
}

pub(super) extern "C" fn transform_set_scale(this: Id, _: Sel, value: float32x4_t) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.scale.set(lanes));
}

pub(super) extern "C" fn transform_set_scale_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.set_part(|state| &mut state.scale, time, lanes));
}

pub(super) extern "C" fn transform_shear_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).shear;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_shear(this: Id, _: Sel) -> float32x4_t {
    let value = TRANSFORMS.read(this, |state| state.shear.latest).unwrap_or([0.0; 3]);
    to_float3(value.map(|side| side as f32))
}

pub(super) extern "C" fn transform_set_shear(this: Id, _: Sel, value: float32x4_t) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.shear.set(lanes));
}

pub(super) extern "C" fn transform_set_shear_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value).map(f64::from);
    TRANSFORMS.with(this, |state| state.set_part(|state| &mut state.shear, time, lanes));
}

pub(super) extern "C" fn transform_rotation_matrix_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    let angles = sample_transform_at(this, time).rotation;
    to_float4x4(double4x4_to_float(euler_matrix(angles, ORDER_XYZ)))
}

pub(super) extern "C" fn transform_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLTransform");
    if let Some(state) = TRANSFORMS.read(this, Clone::clone) {
        TRANSFORMS.set(cloned, state);
    }
    cloned
}

// ----- MDLTransformStack and Ops -----

//! The methods of `MDLTransform`.
//!
//! Used by `super` (`transforms`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn transform_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    TRANSFORMS.set(this, TransformState::default());
    this
}

pub(super) extern "C" fn transform_init_matrix(this: Id, _: Sel, matrix: Float4x4) -> Id {
    transform_init_matrix_resets(this, 0, matrix, false)
}

pub(super) extern "C" fn transform_init_matrix_resets(this: Id, _: Sel, matrix: Float4x4, resets: bool) -> Id {
    transform_init(this, 0);
    let sample = decompose_srt_matrix(float4x4_to_double(from_float4x4(matrix)));
    TRANSFORMS.set(
        this,
        TransformState {
            times: vec![0.0],
            samples: vec![sample],
            resets_transform: resets,
        },
    );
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
            let call: extern "C" fn(Id, Sel) -> Float4x4 = unsafe { std::mem::transmute(implementation) };
            return transform_init_matrix_resets(this, 0, call(component, selector), resets);
        }
    }
    TRANSFORMS.with(this, |state| state.resets_transform = resets);
    this
}

pub(super) extern "C" fn transform_set_identity(this: Id, _: Sel) {
    TRANSFORMS.with(this, |state| {
        state.times = vec![0.0];
        state.samples = vec![TransformSample::default()];
    });
}

pub(super) extern "C" fn transform_local_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    let sample = sample_transform_at(this, time);
    let matrix = compose_srt_matrix(sample.translation, sample.rotation, sample.shear, sample.scale);
    to_float4x4(double4x4_to_float(matrix))
}

pub(super) extern "C" fn transform_matrix(this: Id, _: Sel) -> Float4x4 {
    transform_local_at(this, 0, 0.0)
}

pub(super) extern "C" fn transform_set_matrix(this: Id, _: Sel, matrix: Float4x4) {
    transform_set_matrix_at(this, 0, matrix, 0.0);
}

pub(super) extern "C" fn transform_set_matrix_at(this: Id, _: Sel, matrix: Float4x4, time: f64) {
    let decomposed = decompose_srt_matrix(float4x4_to_double(from_float4x4(matrix)));
    edit_transform_sample(this, time, |sample| *sample = decomposed);
}

pub(super) extern "C" fn transform_resets(this: Id, _: Sel) -> bool {
    TRANSFORMS.read(this, |state| state.resets_transform).unwrap_or(false)
}

pub(super) extern "C" fn transform_set_resets(this: Id, _: Sel, resets: bool) {
    TRANSFORMS.with(this, |state| state.resets_transform = resets);
}

pub(super) extern "C" fn transform_min_time(this: Id, _: Sel) -> f64 {
    TRANSFORMS
        .read(this, |state| state.times.first().copied().unwrap_or(0.0))
        .unwrap_or(0.0)
}

pub(super) extern "C" fn transform_max_time(this: Id, _: Sel) -> f64 {
    TRANSFORMS
        .read(this, |state| state.times.last().copied().unwrap_or(0.0))
        .unwrap_or(0.0)
}

pub(super) extern "C" fn transform_key_times(this: Id, _: Sel) -> Id {
    let times: Vec<Id> = TRANSFORMS
        .read(this, |state| {
            state.times.iter().copied().map(collections::number_float).collect()
        })
        .unwrap_or_default();
    collections::array_autoreleased(&times)
}

pub(super) extern "C" fn transform_translation_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).translation;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_translation(this: Id, _: Sel) -> float32x4_t {
    transform_translation_at(this, 0, 0.0)
}

pub(super) extern "C" fn transform_set_translation(this: Id, _: Sel, value: float32x4_t) {
    transform_set_translation_at(this, 0, value, 0.0);
}

pub(super) extern "C" fn transform_set_translation_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value);
    edit_transform_sample(this, time, |sample| {
        sample.translation = [f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])];
    });
}

pub(super) extern "C" fn transform_rotation_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).rotation;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_rotation(this: Id, _: Sel) -> float32x4_t {
    transform_rotation_at(this, 0, 0.0)
}

pub(super) extern "C" fn transform_set_rotation(this: Id, _: Sel, value: float32x4_t) {
    transform_set_rotation_at(this, 0, value, 0.0);
}

pub(super) extern "C" fn transform_set_rotation_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value);
    edit_transform_sample(this, time, |sample| {
        sample.rotation = [f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])];
    });
}

pub(super) extern "C" fn transform_scale_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).scale;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_scale(this: Id, _: Sel) -> float32x4_t {
    transform_scale_at(this, 0, 0.0)
}

pub(super) extern "C" fn transform_set_scale(this: Id, _: Sel, value: float32x4_t) {
    transform_set_scale_at(this, 0, value, 0.0);
}

pub(super) extern "C" fn transform_set_scale_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value);
    edit_transform_sample(this, time, |sample| {
        sample.scale = [f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])];
    });
}

pub(super) extern "C" fn transform_shear_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let value = sample_transform_at(this, time).shear;
    to_float3([value[0] as f32, value[1] as f32, value[2] as f32])
}

pub(super) extern "C" fn transform_shear(this: Id, _: Sel) -> float32x4_t {
    transform_shear_at(this, 0, 0.0)
}

pub(super) extern "C" fn transform_set_shear(this: Id, _: Sel, value: float32x4_t) {
    transform_set_shear_at(this, 0, value, 0.0);
}

pub(super) extern "C" fn transform_set_shear_at(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value);
    edit_transform_sample(this, time, |sample| {
        sample.shear = [f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])];
    });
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

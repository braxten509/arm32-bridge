//! The methods of a material property.
//!
//! Used by `super` (`materials`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn property_init(this: Id, _: Sel, name: Id, semantic: usize) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_name(this, 0, name);
    PROPERTIES.set(
        this,
        PropertyState {
            semantic,
            ..PropertyState::default()
        },
    );
    this
}

pub(super) extern "C" fn property_init_float(this: Id, _: Sel, name: Id, semantic: usize, value: f32) -> Id {
    property_init(this, 0, name, semantic);
    property_set_float(this, 0, value);
    this
}

pub(super) extern "C" fn property_init_float2(this: Id, _: Sel, name: Id, semantic: usize, value: float32x2_t) -> Id {
    property_init(this, 0, name, semantic);
    property_set_float2(this, 0, value);
    this
}

pub(super) extern "C" fn property_init_float3(this: Id, _: Sel, name: Id, semantic: usize, value: float32x4_t) -> Id {
    property_init(this, 0, name, semantic);
    property_set_float3(this, 0, value);
    this
}

pub(super) extern "C" fn property_init_float4(this: Id, _: Sel, name: Id, semantic: usize, value: float32x4_t) -> Id {
    property_init(this, 0, name, semantic);
    property_set_float4(this, 0, value);
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn property_init_matrix(
    this: Id,
    _: Sel,
    name: Id,
    semantic: usize,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) -> Id {
    property_init(this, 0, name, semantic);
    property_set_matrix(this, 0, first, second, third, fourth);
    this
}

pub(super) extern "C" fn property_init_url(this: Id, _: Sel, name: Id, semantic: usize, url: Id) -> Id {
    property_init(this, 0, name, semantic);
    property_set_url(this, 0, url);
    this
}

pub(super) extern "C" fn property_init_string(this: Id, _: Sel, name: Id, semantic: usize, text: Id) -> Id {
    property_init(this, 0, name, semantic);
    property_set_string(this, 0, text);
    this
}

pub(super) extern "C" fn property_init_sampler(this: Id, _: Sel, name: Id, semantic: usize, sampler: Id) -> Id {
    property_init(this, 0, name, semantic);
    property_set_sampler(this, 0, sampler);
    this
}

pub(super) extern "C" fn property_init_color(this: Id, _: Sel, name: Id, semantic: usize, color: Id) -> Id {
    property_init(this, 0, name, semantic);
    property_set_color(this, 0, color);
    this
}

pub(super) extern "C" fn property_copy_from(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    if let Some(state) = PROPERTIES.read(other, Clone::clone) {
        PROPERTIES.set(this, state);
    }
    property_set_string_raw(this, 0, property_string(other, 0));
    property_set_url_raw(this, 0, property_url(other, 0));
    property_set_sampler_raw(this, 0, property_sampler(other, 0));
    property_set_color_raw(this, 0, property_color(other, 0));
}

pub(super) extern "C" fn property_semantic(this: Id, _: Sel) -> usize {
    PROPERTIES.read(this, |state| state.semantic).unwrap_or(0)
}

pub(super) extern "C" fn property_set_semantic(this: Id, _: Sel, semantic: usize) {
    PROPERTIES.with(this, |state| state.semantic = semantic);
}

pub(super) extern "C" fn property_type(this: Id, _: Sel) -> usize {
    PROPERTIES
        .read(this, |state| state.value_type)
        .unwrap_or(PROPERTY_TYPE_NONE)
}

pub(super) extern "C" fn property_set_type(this: Id, _: Sel, value_type: usize) {
    PROPERTIES.with(this, |state| state.value_type = value_type);
}

pub(super) extern "C" fn property_set_string(this: Id, _: Sel, value: Id) {
    property_set_string_raw(this, 0, value);
    PROPERTIES.with(this, |state| state.value_type = PROPERTY_TYPE_STRING);
}

pub(super) extern "C" fn property_set_url(this: Id, _: Sel, value: Id) {
    property_set_url_raw(this, 0, value);
    PROPERTIES.with(this, |state| state.value_type = PROPERTY_TYPE_URL);
}

pub(super) extern "C" fn property_set_sampler(this: Id, _: Sel, value: Id) {
    property_set_sampler_raw(this, 0, value);
    PROPERTIES.with(this, |state| state.value_type = PROPERTY_TYPE_TEXTURE);
}

pub(super) extern "C" fn property_set_color(this: Id, _: Sel, value: Id) {
    property_set_color_raw(this, 0, value);
    let rgba = super::super::textures::cg_color_to_rgba(value, [0.0, 0.0, 0.0, 1.0]);
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_COLOR;
        state.floats = rgba;
    });
}

pub(super) extern "C" fn property_float(this: Id, _: Sel) -> f32 {
    PROPERTIES.read(this, |state| state.floats[0]).unwrap_or(0.0)
}

pub(super) extern "C" fn property_set_float(this: Id, _: Sel, value: f32) {
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_FLOAT;
        state.floats = [value, value, value, 1.0];
    });
}

pub(super) extern "C" fn property_float2(this: Id, _: Sel) -> float32x2_t {
    let lanes = PROPERTIES.read(this, |state| state.floats).unwrap_or([0.0; 4]);
    to_float2([lanes[0], lanes[1]])
}

pub(super) extern "C" fn property_set_float2(this: Id, _: Sel, value: float32x2_t) {
    let pair = from_float2(value);
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_FLOAT2;
        state.floats = [pair[0], pair[1], 0.0, 1.0];
    });
}

pub(super) extern "C" fn property_float3(this: Id, _: Sel) -> float32x4_t {
    let lanes = PROPERTIES.read(this, |state| state.floats).unwrap_or([0.0; 4]);
    to_float3([lanes[0], lanes[1], lanes[2]])
}

pub(super) extern "C" fn property_set_float3(this: Id, _: Sel, value: float32x4_t) {
    let triple = from_float3(value);
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_FLOAT3;
        state.floats = [triple[0], triple[1], triple[2], 1.0];
    });
}

pub(super) extern "C" fn property_float4(this: Id, _: Sel) -> float32x4_t {
    to_float4(PROPERTIES.read(this, |state| state.floats).unwrap_or([0.0; 4]))
}

pub(super) extern "C" fn property_set_float4(this: Id, _: Sel, value: float32x4_t) {
    let quad = from_float4(value);
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_FLOAT4;
        state.floats = quad;
    });
}

pub(super) extern "C" fn property_matrix(this: Id, _: Sel) -> Float4x4 {
    to_float4x4(
        PROPERTIES
            .read(this, |state| state.matrix)
            .unwrap_or(PropertyState::default().matrix),
    )
}

pub(super) extern "C" fn property_set_matrix(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    let columns = from_float4x4(Float4x4 {
        columns: [first, second, third, fourth],
    });
    PROPERTIES.with(this, |state| {
        state.value_type = PROPERTY_TYPE_MATRIX44;
        state.matrix = columns;
    });
}

pub(super) extern "C" fn property_luminance(this: Id, _: Sel) -> f32 {
    let lanes = PROPERTIES.read(this, |state| state.floats).unwrap_or([0.0; 4]);
    0.2126 * lanes[0] + 0.7152 * lanes[1] + 0.0722 * lanes[2]
}

pub(super) extern "C" fn property_set_luminance(this: Id, _: Sel, value: f32) {
    property_set_float(this, 0, value);
}

pub(super) extern "C" fn property_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLMaterialProperty");
    property_init(cloned, 0, property_name(this, 0), property_semantic(this, 0));
    property_copy_from(cloned, 0, this);
    cloned
}

// ----- Scattering functions -----

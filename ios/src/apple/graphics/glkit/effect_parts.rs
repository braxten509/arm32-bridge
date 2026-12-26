//! The parts of a GLKit effect: transform, lights, material, textures and fog.
//!
//! Used by `super::register`, `super::effect` (which makes and reads the parts), `super::shading`
//! and `super::skybox`. Uses `super::{math, numbers}` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the transform, the light, the material, the texture, the fog.
//!
//! All starting values were read from Apple's own effect.

use super::math::{matrix3_invert_and_transpose, Matrix3, Matrix4, Vector3, Vector4, IDENTITY_4};
use super::numbers::{self, number_property};
use super::{call_parent, textures};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const TEXTURE_CUBE_MAP: u32 = 0x8513;
/// `GLKTextureEnvModeModulate`.
const MODE_MULTIPLY: i32 = 1;
/// A light with this cutoff shines in all directions.
pub(super) const NO_CUTOFF: f32 = 180.0;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

/// Defines the classes of all parts.
pub(super) fn register() {
    let property = define_class("GLKEffectProperty", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(property, &[("dealloc", dealloc as usize)]);
    register_transform();
    register_light();
    register_material();
    register_texture();
    register_fog();
}

extern "C" fn dealloc(this: Id, _: Sel) {
    numbers::forget(this);
    call_parent(this, "NSObject", "dealloc");
}

fn register_transform() {
    let transform = define_class("GLKEffectPropertyTransform", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        transform,
        &[
            ("modelviewMatrix", modelview as usize),
            ("setModelviewMatrix:", set_modelview as usize),
            ("projectionMatrix", projection as usize),
            ("setProjectionMatrix:", set_projection as usize),
            ("normalMatrix", normal_matrix as usize),
        ],
    );
}

number_property!(modelview, set_modelview, "modelviewMatrix", Matrix4, IDENTITY_4.values);
number_property!(
    projection,
    set_projection,
    "projectionMatrix",
    Matrix4,
    IDENTITY_4.values
);

/// A transform's modelview and projection matrices; without a transform both change nothing.
pub(super) fn matrices(transform: Id) -> (Matrix4, Matrix4) {
    if transform == 0 {
        (IDENTITY_4, IDENTITY_4)
    } else {
        (modelview(transform, 0), projection(transform, 0))
    }
}

/// The upper left three by three numbers.
fn turning_part(matrix: &Matrix4) -> Matrix3 {
    Matrix3 {
        values: std::array::from_fn(|index| matrix.values[index / 3 * 4 + index % 3]),
    }
}

pub(super) extern "C" fn normal_matrix(this: Id, _: Sel) -> Matrix3 {
    matrix3_invert_and_transpose(turning_part(&modelview(this, 0)), std::ptr::null_mut())
}

/// `matrix * vector`.
fn moved(matrix: &Matrix4, vector: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|row| {
        (0..4)
            .map(|column| matrix.values[column * 4 + row] * vector[column])
            .sum()
    })
}

fn register_light() {
    let light = define_class("GLKEffectPropertyLight", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        light,
        &[
            ("enabled", light_enabled as usize),
            ("setEnabled:", set_light_enabled as usize),
            ("position", position as usize),
            ("setPosition:", set_position as usize),
            ("ambientColor", light_ambient as usize),
            ("setAmbientColor:", set_light_ambient as usize),
            ("diffuseColor", light_diffuse as usize),
            ("setDiffuseColor:", set_light_diffuse as usize),
            ("specularColor", light_specular as usize),
            ("setSpecularColor:", set_light_specular as usize),
            ("spotDirection", spot_direction as usize),
            ("setSpotDirection:", set_spot_direction as usize),
            ("spotExponent", spot_exponent as usize),
            ("setSpotExponent:", set_spot_exponent as usize),
            ("spotCutoff", spot_cutoff as usize),
            ("setSpotCutoff:", set_spot_cutoff as usize),
            ("constantAttenuation", constant_loss as usize),
            ("setConstantAttenuation:", set_constant_loss as usize),
            ("linearAttenuation", linear_loss as usize),
            ("setLinearAttenuation:", set_linear_loss as usize),
            ("quadraticAttenuation", quadratic_loss as usize),
            ("setQuadraticAttenuation:", set_quadratic_loss as usize),
            ("transform", light_transform as usize),
            ("setTransform:", set_light_transform as usize),
        ],
    );
}

define_property!(light_enabled, set_light_enabled, "enabled", bool, false);
define_property!(light_transform, set_light_transform, "transform", id, 0);
define_property!(spot_exponent, set_spot_exponent, "spotExponent", f32, 0.0);
define_property!(spot_cutoff, set_spot_cutoff, "spotCutoff", f32, NO_CUTOFF as f64);
define_property!(constant_loss, set_constant_loss, "constantAttenuation", f32, 1.0);
define_property!(linear_loss, set_linear_loss, "linearAttenuation", f32, 0.0);
define_property!(quadratic_loss, set_quadratic_loss, "quadraticAttenuation", f32, 0.0);
number_property!(light_ambient, set_light_ambient, "ambientColor", Vector4, BLACK);
number_property!(light_diffuse, set_light_diffuse, "diffuseColor", Vector4, WHITE);
number_property!(light_specular, set_light_specular, "specularColor", Vector4, WHITE);
number_property!(position, keep_position, "position", Vector4, [0.0, 0.0, 1.0, 0.0]);
number_property!(
    spot_direction,
    keep_spot_direction,
    "spotDirection",
    Vector3,
    [0.0, 0.0, -1.0]
);

/// The place is moved by the light's transform when it is set; a later transform leaves it there.
extern "C" fn set_position(this: Id, selector: Sel, place: Vector4) {
    keep_position(this, selector, place);
    let (modelview, _) = matrices(light_transform(this, 0));
    numbers::write(this, "movedPosition", moved(&modelview, place.values));
}

extern "C" fn set_spot_direction(this: Id, selector: Sel, direction: Vector3) {
    keep_spot_direction(this, selector, direction);
    let (modelview, _) = matrices(light_transform(this, 0));
    let [x, y, z] = direction.values;
    numbers::write(this, "movedSpotDirection", moved(&modelview, [x, y, z, 0.0]));
}

/// A new light; only the first one of an effect shines white.
pub(super) fn start_light(light: Id, transform: Id, shines: bool) {
    set_light_transform(light, 0, transform);
    if !shines {
        numbers::write(light, "diffuseColor", BLACK);
        numbers::write(light, "specularColor", BLACK);
    }
}

/// A light that is on, as six groups of four numbers in the shader's order.
pub(super) fn light_numbers(light: Id) -> Option<[f32; 24]> {
    if light == 0 || !light_enabled(light, 0) {
        return None;
    }
    let mut all = [0.0; 24];
    let direction = numbers::read(light, "movedSpotDirection", [0.0, 0.0, -1.0, 0.0]);
    let cutoff = spot_cutoff(light, 0);
    // No angle has a cosine under -1, so -2 stands for "everywhere".
    let edge = if cutoff >= NO_CUTOFF {
        -2.0
    } else {
        cutoff.to_radians().cos()
    };
    let groups = [
        numbers::read(light, "movedPosition", [0.0, 0.0, 1.0, 0.0]),
        light_ambient(light, 0).values,
        light_diffuse(light, 0).values,
        light_specular(light, 0).values,
        [direction[0], direction[1], direction[2], edge],
        [
            constant_loss(light, 0),
            linear_loss(light, 0),
            quadratic_loss(light, 0),
            spot_exponent(light, 0),
        ],
    ];
    for (to, group) in all.chunks_exact_mut(4).zip(groups) {
        to.copy_from_slice(&group);
    }
    Some(all)
}

fn register_material() {
    let material = define_class("GLKEffectPropertyMaterial", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        material,
        &[
            ("ambientColor", ambient as usize),
            ("setAmbientColor:", set_ambient as usize),
            ("diffuseColor", diffuse as usize),
            ("setDiffuseColor:", set_diffuse as usize),
            ("specularColor", specular as usize),
            ("setSpecularColor:", set_specular as usize),
            ("emissiveColor", emissive as usize),
            ("setEmissiveColor:", set_emissive as usize),
            ("shininess", shininess as usize),
            ("setShininess:", set_shininess as usize),
        ],
    );
}

number_property!(ambient, set_ambient, "ambientColor", Vector4, [0.2, 0.2, 0.2, 1.0]);
number_property!(diffuse, set_diffuse, "diffuseColor", Vector4, [0.8, 0.8, 0.8, 1.0]);
number_property!(specular, set_specular, "specularColor", Vector4, BLACK);
number_property!(emissive, set_emissive, "emissiveColor", Vector4, BLACK);
define_property!(shininess, set_shininess, "shininess", f32, 0.0);

/// Emissive, ambient, diffuse and specular color, and the shininess. A missing part has its starting values.
pub(super) fn material_numbers(material: Id) -> ([[f32; 4]; 4], f32) {
    let colors = [emissive, ambient, diffuse, specular].map(|read| read(material, 0).values);
    (colors, shininess(material, 0))
}

fn register_texture() {
    let texture = define_class("GLKEffectPropertyTexture", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        texture,
        &[
            ("enabled", texture_enabled as usize),
            ("setEnabled:", set_texture_enabled as usize),
            ("name", textures::name as usize),
            ("setName:", textures::set_name as usize),
            ("target", textures::target as usize),
            ("setTarget:", textures::set_target as usize),
            ("envMode", mix_mode as usize),
            ("setEnvMode:", set_mix_mode as usize),
        ],
    );
}

define_property!(texture_enabled, set_texture_enabled, "enabled", bool, true);
define_property!(mix_mode, set_mix_mode, "envMode", i32, MODE_MULTIPLY);

/// A new part for the pictures of a cube's six sides.
pub(super) fn start_cube_texture(texture: Id) {
    textures::set_target(texture, 0, TEXTURE_CUBE_MAP);
}

/// A texture that is on: its OpenGL name, target, and how it mixes with the color.
pub(super) fn texture_numbers(texture: Id) -> Option<(u32, u32, i32)> {
    (texture != 0 && texture_enabled(texture, 0)).then(|| {
        (
            textures::name(texture, 0),
            textures::target(texture, 0),
            mix_mode(texture, 0),
        )
    })
}

fn register_fog() {
    let fog = define_class("GLKEffectPropertyFog", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        fog,
        &[
            ("enabled", fog_enabled as usize),
            ("setEnabled:", set_fog_enabled as usize),
            ("mode", fog_mode as usize),
            ("setMode:", set_fog_mode as usize),
            ("color", fog_color as usize),
            ("setColor:", set_fog_color as usize),
            ("density", fog_density as usize),
            ("setDensity:", set_fog_density as usize),
            ("start", fog_start as usize),
            ("setStart:", set_fog_start as usize),
            ("end", fog_end as usize),
            ("setEnd:", set_fog_end as usize),
        ],
    );
}

define_property!(fog_enabled, set_fog_enabled, "enabled", bool, false);
define_property!(fog_mode, set_fog_mode, "mode", i32, 0);
define_property!(fog_density, set_fog_density, "density", f32, 1.0);
define_property!(fog_start, set_fog_start, "start", f32, 0.0);
define_property!(fog_end, set_fog_end, "end", f32, 1.0);
number_property!(fog_color, set_fog_color, "color", Vector4, [0.0; 4]);

/// Fog that is on: its mode, color, and density, start and end.
pub(super) fn fog_numbers(fog: Id) -> Option<(i32, [f32; 4], [f32; 3])> {
    (fog != 0 && fog_enabled(fog, 0)).then(|| {
        let reach = [fog_density(fog, 0), fog_start(fog, 0), fog_end(fog, 0)];
        (fog_mode(fog, 0), fog_color(fog, 0).values, reach)
    })
}

/// The part kept under `key`, or 0 when the game never asked for it.
pub(super) fn existing(effect: Id, key: &'static str) -> Id {
    property_get(effect, key).unwrap_or(0) as Id
}

/// A new part of that class; the caller owns it.
pub(super) fn new_part(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

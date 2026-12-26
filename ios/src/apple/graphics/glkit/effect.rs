//! `GLKBaseEffect` and `GLKReflectionMapEffect`: ready-made shading for games without shaders of their own.
//!
//! Used by `super::register`. Uses `super::{effect_parts, math, numbers, shading}` and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the parts made on first use, the effect's own settings, and
//! `prepare`, which gathers everything for the shader.

use super::effect_parts::{self as parts, existing, new_part};
use super::math::{Matrix3, Vector4, IDENTITY_3};
use super::numbers::{self, number_property};
use super::shading::{self, Look, Picture};
use super::{call_parent, stack};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const LIGHTS: [&str; 3] = ["light0", "light1", "light2"];
const TRANSFORM: &str = "transform";
const MATERIAL: &str = "material";
const FOG: &str = "fog";
const TEXTURES: [&str; 2] = ["texture2d0", "texture2d1"];
const CUBE_TEXTURE: &str = "textureCubeMap";

/// Defines both effect classes.
pub(super) fn register() {
    let effect = define_class("GLKBaseEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[
            ("init", init as usize),
            ("transform", transform as usize),
            ("light0", first_light as usize),
            ("light1", second_light as usize),
            ("light2", third_light as usize),
            ("material", material as usize),
            ("texture2d0", first_texture as usize),
            ("texture2d1", second_texture as usize),
            ("fog", fog as usize),
            ("lightingType", lighting_type as usize),
            ("setLightingType:", set_lighting_type as usize),
            ("lightModelTwoSided", two_sided as usize),
            ("setLightModelTwoSided:", set_two_sided as usize),
            ("lightModelAmbientColor", scene_ambient as usize),
            ("setLightModelAmbientColor:", set_scene_ambient as usize),
            ("useConstantColor", uses_constant_color as usize),
            ("setUseConstantColor:", set_uses_constant_color as usize),
            ("constantColor", constant_color as usize),
            ("setConstantColor:", set_constant_color as usize),
            ("colorMaterialEnabled", color_is_material as usize),
            ("setColorMaterialEnabled:", set_color_is_material as usize),
            ("textureOrder", texture_order as usize),
            ("setTextureOrder:", set_texture_order as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("prepareToDraw", prepare as usize),
            ("dealloc", dealloc as usize),
        ],
    );
    let reflecting = define_class("GLKReflectionMapEffect", "GLKBaseEffect", OBJECT_INSTANCE_SIZE);
    methods(
        reflecting,
        &[
            ("textureCubeMap", cube_texture as usize),
            ("matrix", reflection_matrix as usize),
            ("setMatrix:", set_reflection_matrix as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    set_label(this, 0, string::make("GLKBaseEffect"));
    this
}

extern "C" fn dealloc(this: Id, _: Sel) {
    numbers::forget(this);
    call_parent(this, "NSObject", "dealloc");
}

/// Gives an effect's part, making it when the game asks for it the first time.
pub(super) fn part(effect: Id, key: &'static str, class: &str, start: impl FnOnce(Id)) -> Id {
    let found = existing(effect, key);
    if found != 0 {
        return found;
    }
    let made = new_part(class);
    start(made);
    property_set_object(effect, key, made);
    counted::release(made);
    made
}

pub(super) extern "C" fn transform(this: Id, _: Sel) -> Id {
    part(this, TRANSFORM, "GLKEffectPropertyTransform", |_| {})
}

fn light(this: Id, index: usize) -> Id {
    let moves_with = transform(this, 0);
    part(this, LIGHTS[index], "GLKEffectPropertyLight", |light| {
        parts::start_light(light, moves_with, index == 0)
    })
}

extern "C" fn first_light(this: Id, _: Sel) -> Id {
    light(this, 0)
}

extern "C" fn second_light(this: Id, _: Sel) -> Id {
    light(this, 1)
}

extern "C" fn third_light(this: Id, _: Sel) -> Id {
    light(this, 2)
}

extern "C" fn material(this: Id, _: Sel) -> Id {
    part(this, MATERIAL, "GLKEffectPropertyMaterial", |_| {})
}

extern "C" fn first_texture(this: Id, _: Sel) -> Id {
    part(this, TEXTURES[0], "GLKEffectPropertyTexture", |_| {})
}

extern "C" fn second_texture(this: Id, _: Sel) -> Id {
    part(this, TEXTURES[1], "GLKEffectPropertyTexture", |_| {})
}

extern "C" fn fog(this: Id, _: Sel) -> Id {
    part(this, FOG, "GLKEffectPropertyFog", |_| {})
}

pub(super) extern "C" fn cube_texture(this: Id, _: Sel) -> Id {
    part(
        this,
        CUBE_TEXTURE,
        "GLKEffectPropertyTexture",
        parts::start_cube_texture,
    )
}

define_property!(lighting_type, set_lighting_type, "lightingType", i32, 0);
define_property!(two_sided, set_two_sided, "lightModelTwoSided", bool, false);
define_property!(
    uses_constant_color,
    set_uses_constant_color,
    "useConstantColor",
    bool,
    true
);
define_property!(
    color_is_material,
    set_color_is_material,
    "colorMaterialEnabled",
    bool,
    false
);
define_property!(texture_order, set_texture_order, "textureOrder", copy, 0);
define_property!(label, set_label, "label", copy, 0);
number_property!(constant_color, set_constant_color, "constantColor", Vector4, [1.0; 4]);
number_property!(
    scene_ambient,
    set_scene_ambient,
    "lightModelAmbientColor",
    Vector4,
    [0.2, 0.2, 0.2, 1.0]
);
number_property!(
    reflection_matrix,
    set_reflection_matrix,
    "matrix",
    Matrix3,
    IDENTITY_3.values
);

/// Whether the game wants the second texture put on before the first.
fn second_goes_first(this: Id) -> bool {
    let order = texture_order(this, 0);
    let second = existing(this, TEXTURES[1]);
    order != 0
        && second != 0
        && runtime::send(order, "count", &[]) > 0
        && runtime::send(order, "objectAtIndex:", &[0]) == second
}

/// `-prepareToDraw`: puts the shader for the present settings to use, with their values.
///
/// Parts the game never asked for are off, also textures, which are on once asked for.
extern "C" fn prepare(this: Id, _: Sel) {
    let (modelview, projection) = parts::matrices(existing(this, TRANSFORM));
    let normals = match existing(this, TRANSFORM) {
        0 => IDENTITY_3,
        transform => parts::normal_matrix(transform, 0),
    };
    let lights: Vec<[f32; 24]> = LIGHTS
        .iter()
        .filter_map(|key| parts::light_numbers(existing(this, key)))
        .collect();
    let picture =
        |key| parts::texture_numbers(existing(this, key)).map(|(name, target, mode)| Picture { name, target, mode });
    let (material, shininess) = parts::material_numbers(existing(this, MATERIAL));
    shading::prepare(&Look {
        modelview,
        whole: stack::multiply(&projection, &modelview),
        normals,
        lights,
        per_pixel: lighting_type(this, 0) != 0,
        two_sided: two_sided(this, 0),
        color_is_material: color_is_material(this, 0),
        scene_ambient: scene_ambient(this, 0).values,
        material,
        shininess,
        constant_color: uses_constant_color(this, 0).then(|| constant_color(this, 0).values),
        pictures: TEXTURES.map(picture),
        second_goes_first: second_goes_first(this),
        cube: picture(CUBE_TEXTURE),
        reflection: reflection_matrix(this, 0),
        fog: parts::fog_numbers(existing(this, FOG)),
    });
}

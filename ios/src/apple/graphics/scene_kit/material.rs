//! `SCNMaterialProperty`, `SCNMaterial`, and material channel resolution.
//!
//! Used by `super::register`, `super::geometry`, `super::scene`, `super::renderer`, and
//! `super::shading`. Resolves colors, numbers and pictures (`super::contents`) into RGBA colors or bilinearly
//! sampled textures.
//!
//! Uses `super::contents`, `super::math`, `super::programs`, `super::surface_pictures`, `super::texture`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::drawing`, `crate::apple::shared::{counted, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: lighting-model and blend/cull constants, `ResolvedMaterial`,
//! public `register`, `resolve_property_contents`, `resolve_material`, and
//! `lazy_material_property`, and Objective-C methods for `SCNMaterialProperty` and `SCNMaterial`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::contents::picture_in;
use super::light_space::{color_in_light, is_linear};
use super::math::{ScnMatrix4, MATRIX4_IDENTITY};
use super::programs;
use super::surface_pictures::{surface_of, Part, Surface};
use super::texture::{SampledTexture, WRAP_CLAMP};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{copy_settings, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// `SCNCullModeBack`.
pub const CULL_BACK: isize = 0;
/// `SCNCullModeFront`.
pub const CULL_FRONT: isize = 1;
/// `SCNFilterModeNone` and `SCNFilterModeNearest`.
const FILTER_NONE: isize = 0;
const FILTER_NEAREST: isize = 1;

/// `SCNBlendModeAlpha`.
pub const BLEND_ALPHA: isize = 0;
/// `SCNBlendModeAdd`.
pub const BLEND_ADD: isize = 1;
/// `SCNBlendModeSubtract`.
pub const BLEND_SUBTRACT: isize = 2;
/// `SCNBlendModeMultiply`.
pub const BLEND_MULTIPLY: isize = 3;
/// `SCNBlendModeScreen`.
pub const BLEND_SCREEN: isize = 4;
/// `SCNBlendModeReplace`.
pub const BLEND_REPLACE: isize = 5;
/// How a plain color that is partly clear mixes on Apple's system: its clearness counts twice.
pub const BLEND_CLEAR_COLOR: isize = -1;
/// Per-channel RGB transparency (`SCNTransparencyModeRGBZero` with a colored `transparent` value).
pub const BLEND_CHANNEL_ALPHA: isize = -2;

/// Settings that are only remembered.
const MATERIAL_SETTINGS: &[(&str, Setting)] = &[
    ("locksAmbientWithDiffuse", Setting::Flag(true)),
    ("transparencyMode", Setting::Integer(0)),
];

/// How light the plain gray is that each part of a new material begins with.
const FIRST_COLORS: &[(&str, f64)] = &[
    ("scnMatDiffuse", 1.0),
    ("scnMatAmbient", HALF_GRAY),
    ("scnMatSpecular", 0.0),
    ("scnMatEmission", 0.0),
    ("scnMatTransparent", 1.0),
    ("scnMatReflective", 0.0),
    ("scnMatMultiply", 1.0),
    ("scnMatNormal", 1.0),
    ("scnMatMetalness", 0.0),
    ("scnMatRoughness", HALF_GRAY),
    ("scnMatSelfIllumination", 0.0),
    ("scnMatAmbientOcclusion", 1.0),
    (DISPLACEMENT, 0.0),
];
/// What a new material answers for some parts: a gray that stands for `DARK_GRAY` of light.
const HALF_GRAY: f64 = 0.4845;
const DARK_GRAY: f32 = 0.2;
const DISPLACEMENT: &str = "scnMatDisplacement";

pub const LIGHTING_MODEL_PHONG: &str = "SCNLightingModelPhong";
pub const LIGHTING_MODEL_BLINN: &str = "SCNLightingModelBlinn";
pub const LIGHTING_MODEL_LAMBERT: &str = "SCNLightingModelLambert";
pub const LIGHTING_MODEL_CONSTANT: &str = "SCNLightingModelConstant";
pub const LIGHTING_MODEL_PHYSICALLY_BASED: &str = "SCNLightingModelPhysicallyBased";

static CONTENTS_TRANSFORMS: Mutex<Option<HashMap<Id, ScnMatrix4>>> = Mutex::new(None);

/// Resolved shading parameters of an `SCNMaterial` for one rendered draw call.
#[derive(Clone)]
pub struct ResolvedMaterial {
    pub diffuse_color: [f32; 4],
    pub diffuse_texture: Option<SampledTexture>,
    pub ambient_color: [f32; 3],
    /// Whether light from everywhere finds that color instead of the surface's own.
    pub own_ambient: bool,
    /// Everything else a surface is made of.
    pub surface: Surface,
    pub shininess: f32,
    pub transparency: f32,
    pub lighting_model: String,
    pub double_sided: bool,
    pub cull_mode: isize,
    pub blend_mode: isize,
    pub writes_depth: bool,
    pub reads_depth: bool,
    pub wireframe: bool,
    pub material_id: Id,
    pub program: Id,
    pub shader_modifiers: Id,
}

impl Default for ResolvedMaterial {
    fn default() -> Self {
        Self {
            diffuse_color: [1.0, 1.0, 1.0, 1.0],
            diffuse_texture: None,
            ambient_color: [1.0, 1.0, 1.0],
            own_ambient: false,
            surface: Surface::default(),
            shininess: 1.0,
            transparency: 1.0,
            lighting_model: LIGHTING_MODEL_BLINN.to_string(),
            double_sided: false,
            cull_mode: CULL_BACK,
            blend_mode: BLEND_ALPHA,
            writes_depth: true,
            reads_depth: true,
            wireframe: false,
            material_id: 0,
            program: 0,
            shader_modifiers: 0,
        }
    }
}

impl ResolvedMaterial {
    /// The color of lines and dots, which no light falls on.
    pub(super) fn plain_color(&self) -> [f32; 4] {
        let ([red, green, blue, alpha], [more_red, more_green, more_blue]) =
            (self.diffuse_color, self.surface.multiply);
        [red * more_red, green * more_green, blue * more_blue, alpha]
    }
}

/// Registers `SCNMaterialProperty`, `SCNMaterial`, `SCNProgram`, `SCNTechnique`, and constants.
pub(super) fn register(registry: &mut Registry) {
    let models = [
        ("SCNLightingModelPhong", LIGHTING_MODEL_PHONG),
        ("SCNLightingModelBlinn", LIGHTING_MODEL_BLINN),
        ("SCNLightingModelLambert", LIGHTING_MODEL_LAMBERT),
        ("SCNLightingModelConstant", LIGHTING_MODEL_CONSTANT),
        ("SCNLightingModelPhysicallyBased", LIGHTING_MODEL_PHYSICALLY_BASED),
    ];
    for (symbol, value) in models {
        registry.data(symbol, leak(string::make(value)));
    }

    let prop_class = define_class("SCNMaterialProperty", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        prop_class,
        &[(
            "materialPropertyWithContents:",
            material_property_with_contents as usize,
        )],
    );
    methods(
        prop_class,
        &[
            ("contents", prop_contents as usize),
            ("setContents:", prop_set_contents as usize),
            ("intensity", prop_intensity as usize),
            ("setIntensity:", prop_set_intensity as usize),
            ("minificationFilter", prop_min_filter as usize),
            ("setMinificationFilter:", prop_set_min_filter as usize),
            ("magnificationFilter", prop_mag_filter as usize),
            ("setMagnificationFilter:", prop_set_mag_filter as usize),
            ("mipFilter", prop_mip_filter as usize),
            ("setMipFilter:", prop_set_mip_filter as usize),
            ("contentsTransform", prop_contents_transform as usize),
            ("setContentsTransform:", prop_set_contents_transform as usize),
            ("wrapS", prop_wrap_horizontal as usize),
            ("setWrapS:", prop_set_wrap_horizontal as usize),
            ("wrapT", prop_wrap_vertical as usize),
            ("setWrapT:", prop_set_wrap_vertical as usize),
            ("mappingChannel", prop_mapping_channel as usize),
            ("setMappingChannel:", prop_set_mapping_channel as usize),
            ("textureComponents", prop_components as usize),
            ("setTextureComponents:", prop_set_components as usize),
        ],
    );

    let material_class = define_class("SCNMaterial", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(material_class, &[("material", material_create as usize)]);
    methods(
        material_class,
        &[
            ("name", material_name as usize),
            ("setName:", material_set_name as usize),
            ("diffuse", material_diffuse as usize),
            ("ambient", material_ambient as usize),
            ("specular", material_specular as usize),
            ("emission", material_emission as usize),
            ("transparent", material_transparent as usize),
            ("reflective", material_reflective as usize),
            ("multiply", material_multiply as usize),
            ("normal", material_normal as usize),
            ("ambientOcclusion", material_ambient_occlusion as usize),
            ("selfIllumination", material_self_illumination as usize),
            ("metalness", material_metalness as usize),
            ("roughness", material_roughness as usize),
            ("displacement", material_displacement as usize),
            ("shininess", material_shininess as usize),
            ("setShininess:", material_set_shininess as usize),
            ("transparency", material_transparency as usize),
            ("setTransparency:", material_set_transparency as usize),
            ("lightingModelName", material_lighting_model as usize),
            ("setLightingModelName:", material_set_lighting_model as usize),
            ("isLitPerPixel", material_lit_per_pixel as usize),
            ("setLitPerPixel:", material_set_lit_per_pixel as usize),
            ("isDoubleSided", material_double_sided as usize),
            ("setDoubleSided:", material_set_double_sided as usize),
            ("cullMode", material_cull_mode as usize),
            ("setCullMode:", material_set_cull_mode as usize),
            ("blendMode", material_blend_mode as usize),
            ("setBlendMode:", material_set_blend_mode as usize),
            ("writesToDepthBuffer", material_writes_depth as usize),
            ("setWritesToDepthBuffer:", material_set_writes_depth as usize),
            ("readsFromDepthBuffer", material_reads_depth as usize),
            ("setReadsFromDepthBuffer:", material_set_reads_depth as usize),
            ("colorBufferWriteMask", material_color_mask as usize),
            ("setColorBufferWriteMask:", material_set_color_mask as usize),
            ("fillMode", material_fill_mode as usize),
            ("setFillMode:", material_set_fill_mode as usize),
            ("program", material_program as usize),
            ("setProgram:", material_set_program as usize),
            ("shaderModifiers", material_shader_modifiers as usize),
            ("setShaderModifiers:", material_set_shader_modifiers as usize),
            ("copyWithZone:", material_copy_with_zone as usize),
        ],
    );
    stored_settings(material_class, MATERIAL_SETTINGS);
    programs::register();
}

/// What a property gives a color, and its picture, in the numbers the scene reckons with.
pub(super) fn resolve_color_contents(property: Id, default_color: [f32; 4]) -> ([f32; 4], Option<SampledTexture>) {
    if !is_linear() || property == 0 {
        return resolve_property_contents(property, default_color);
    }
    // Its strength comes on top of the light, not of the color.
    let intensity = intensity_of(property);
    let (color, texture) = resolve_property_contents(property, default_color);
    if let Some(mut texture) = texture {
        texture.in_light = true;
        return (color, Some(texture));
    }
    let [red, green, blue, alpha] = color;
    let plain = |part: f32| if intensity > 0.0 { part / intensity } else { 0.0 };
    let [red, green, blue, alpha] = color_in_light([plain(red), plain(green), plain(blue), alpha]);
    ([red * intensity, green * intensity, blue * intensity, alpha], None)
}

/// How strong the light is that a gray stands for, when it is the one a new material begins with; for any other its
/// own number, as on Apple's system.
pub(super) fn number_of_gray(gray: f32) -> f32 {
    const NEAR: f32 = 0.0005;
    if (gray - HALF_GRAY as f32).abs() < NEAR {
        DARK_GRAY
    } else {
        gray
    }
}

/// The color or picture behind a scene. Only the picture has a strength, and only where light is reckoned with.
pub(super) fn resolve_background(property: Id, fallback: [f32; 4]) -> ([f32; 4], Option<SampledTexture>) {
    if property == 0 {
        return (fallback, None);
    }
    if let Some(color) = drawing::rgba_if_color(property_contents(property)) {
        return (color_in_light(color.map(|part| part as f32)), None);
    }
    match resolve_color_contents(property, [1.0; 4]) {
        (color, Some(picture)) => (if is_linear() { color } else { [1.0; 4] }, Some(picture)),
        _ => (fallback, None),
    }
}

/// Resolves an `SCNMaterialProperty`'s contents into an RGBA color and optional sampled texture.
pub fn resolve_property_contents(property: Id, default_color: [f32; 4]) -> ([f32; 4], Option<SampledTexture>) {
    if property == 0 {
        return (default_color, None);
    }
    let intensity = intensity_of(property);
    let contents = prop_contents(property, 0);
    if contents == 0 {
        return (
            [
                default_color[0] * intensity,
                default_color[1] * intensity,
                default_color[2] * intensity,
                default_color[3],
            ],
            None,
        );
    }
    if collections::is_number(contents) {
        let value = held_between(collections::number_as_f64(contents), 0.0, 1.0) * intensity;
        return ([value, value, value, 1.0], None);
    }
    if runtime::is_kind_of(contents, runtime::class_named("UIColor")) {
        if let Some(rgba) = drawing::color_rgba(contents) {
            return (
                [
                    rgba[0] as f32 * intensity,
                    rgba[1] as f32 * intensity,
                    rgba[2] as f32 * intensity,
                    rgba[3] as f32,
                ],
                None,
            );
        }
    }
    if let Some(bitmap) = picture_in(contents) {
        let texture = SampledTexture {
            wrap_horizontal: prop_wrap_horizontal(property, 0),
            wrap_vertical: prop_wrap_vertical(property, 0),
            transform: prop_contents_transform(property, 0),
            smooth: prop_mag_filter(property, 0) != FILTER_NEAREST,
            shrinks: prop_mip_filter(property, 0) != FILTER_NONE,
            on_second: prop_mapping_channel(property, 0) == 1,
            ..SampledTexture::new(bitmap)
        };
        return ([intensity, intensity, intensity, 1.0], Some(texture));
    }
    (default_color, None)
}

/// What a game gave a part of a material; 0 for nothing.
pub(super) fn property_contents(property: Id) -> Id {
    prop_contents(property, 0)
}

pub(super) fn intensity_of(property: Id) -> f32 {
    held_between(prop_intensity(property, 0), 0.0, 10.0)
}

/// `value` between two limits; what is no number at all is the lower one.
fn held_between(value: f64, low: f32, high: f32) -> f32 {
    (value as f32).max(low).min(high)
}

/// Resolves all material channels and render state for an `SCNMaterial` (or default white material).
pub fn resolve_material(material: Id) -> ResolvedMaterial {
    if material == 0 {
        return ResolvedMaterial::default();
    }
    let diffuse_prop = property_get(material, "scnMatDiffuse").unwrap_or(0) as Id;
    let (mut diffuse_color, diffuse_texture) = resolve_color_contents(diffuse_prop, [1.0, 1.0, 1.0, 1.0]);
    let surface = surface_of(material);
    let blend_mode = match material_blend_mode(material, 0) {
        BLEND_ALPHA if surface.solidity_rgb.is_some() => BLEND_CHANNEL_ALPHA,
        BLEND_ALPHA if diffuse_texture.is_none() && diffuse_color[3] < 1.0 => BLEND_CLEAR_COLOR,
        mode => mode,
    };
    diffuse_color[3] *= surface.solidity;
    let model_object = property_get(material, "scnMatLightingModel").unwrap_or(0) as Id;
    let lighting_model = if model_object != 0 {
        string::get(model_object)
    } else {
        LIGHTING_MODEL_BLINN.to_string()
    };
    let ambient_prop = property_get(material, "scnMatAmbient").unwrap_or(0) as Id;
    // Surfaces lit by their surroundings have no ambient part, and a picture of the corners replaces it.
    let is_metallic = lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED;
    let own_ambient = runtime::send(material, "locksAmbientWithDiffuse", &[]) & 0xFF == 0
        && ambient_prop != 0
        && !is_metallic
        && !surface.has(Part::Occlusion);
    let ambient_color = if own_ambient {
        let (rgba, _) = resolve_color_contents(ambient_prop, [1.0, 1.0, 1.0, 1.0]);
        [rgba[0], rgba[1], rgba[2]].map(number_of_gray)
    } else {
        [diffuse_color[0], diffuse_color[1], diffuse_color[2]]
    };
    ResolvedMaterial {
        diffuse_color,
        diffuse_texture,
        ambient_color,
        own_ambient,
        surface,
        shininess: (material_shininess(material, 0) as f32).max(0.01),
        transparency: held_between(material_transparency(material, 0), 0.0, 1.0),
        lighting_model,
        double_sided: material_double_sided(material, 0),
        cull_mode: material_cull_mode(material, 0),
        blend_mode,
        writes_depth: material_writes_depth(material, 0),
        reads_depth: material_reads_depth(material, 0),
        wireframe: material_fill_mode(material, 0) == 1,
        material_id: material,
        program: material_program(material, 0),
        shader_modifiers: material_shader_modifiers(material, 0),
    }
}

/// Allocates or fetches a lazy `SCNMaterialProperty` slot attached to an owner (`SCNMaterial` or `SCNScene`).
pub fn lazy_material_property(owner: Id, key: &'static str) -> Id {
    let existing = property_get(owner, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("SCNMaterialProperty"));
    property_set_object(owner, key, created);
    counted::release(created);
    let first = FIRST_COLORS.iter().find(|(slot, _)| *slot == key);
    if let Some(&(_, gray)) = first {
        prop_set_contents(created, 0, drawing::make_color([gray, gray, gray, 1.0]));
    }
    created
}

define_property!(prop_contents, prop_set_contents, "scnPropContents", id, 0);
define_property!(prop_intensity, prop_set_intensity, "scnPropIntensity", f64, 1.0);
define_property!(prop_min_filter, prop_set_min_filter, "scnPropMinFilter", isize, 2);
define_property!(prop_mag_filter, prop_set_mag_filter, "scnPropMagFilter", isize, 2);
define_property!(prop_mip_filter, prop_set_mip_filter, "scnPropMipFilter", isize, 1);
define_property!(
    prop_wrap_horizontal,
    prop_set_wrap_horizontal,
    "scnPropWrapS",
    isize,
    WRAP_CLAMP
);
define_property!(
    prop_wrap_vertical,
    prop_set_wrap_vertical,
    "scnPropWrapT",
    isize,
    WRAP_CLAMP
);
define_property!(
    prop_mapping_channel,
    prop_set_mapping_channel,
    "scnPropMappingChannel",
    isize,
    0
);
define_property!(prop_components, prop_set_components, "scnPropComponents", isize, 15);

extern "C" fn material_property_with_contents(class: Class, _: Sel, contents: Id) -> Id {
    let created = runtime::alloc_instance(class);
    property_set_object(created, "scnPropContents", contents);
    counted::autorelease(created)
}

extern "C" fn prop_contents_transform(this: Id, _: Sel) -> ScnMatrix4 {
    CONTENTS_TRANSFORMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or(MATRIX4_IDENTITY)
}

extern "C" fn prop_set_contents_transform(this: Id, _: Sel, matrix: ScnMatrix4) {
    CONTENTS_TRANSFORMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, matrix);
}

define_property!(material_name, material_set_name, "scnMatName", copy, 0);
define_property!(material_shininess, material_set_shininess, "scnMatShininess", f64, 1.0);
define_property!(
    material_transparency,
    material_set_transparency,
    "scnMatTransparency",
    f64,
    1.0
);
define_property!(
    material_lit_per_pixel,
    material_set_lit_per_pixel,
    "scnMatLitPerPixel",
    bool,
    true
);
define_property!(
    material_double_sided,
    material_set_double_sided,
    "scnMatDoubleSided",
    bool,
    false
);
define_property!(
    material_cull_mode,
    material_set_cull_mode,
    "scnMatCullMode",
    isize,
    CULL_BACK
);
define_property!(
    material_blend_mode,
    material_set_blend_mode,
    "scnMatBlendMode",
    isize,
    BLEND_ALPHA
);
define_property!(
    material_writes_depth,
    material_set_writes_depth,
    "scnMatWritesDepth",
    bool,
    true
);
define_property!(
    material_reads_depth,
    material_set_reads_depth,
    "scnMatReadsDepth",
    bool,
    true
);
define_property!(
    material_color_mask,
    material_set_color_mask,
    "scnMatColorMask",
    isize,
    15
);
define_property!(material_fill_mode, material_set_fill_mode, "scnMatFillMode", isize, 0);
define_property!(material_program, material_set_program, "scnMatProgram", id, 0);
define_property!(
    material_shader_modifiers,
    material_set_shader_modifiers,
    "scnMatShaderModifiers",
    copy,
    0
);

extern "C" fn material_create(class: Class, _: Sel) -> Id {
    let created = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(created)
}

extern "C" fn material_lighting_model(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "scnMatLightingModel").unwrap_or(0) as Id;
    // One shared string: making one per question would pile up, frame after frame.
    static DEFAULT_MODEL: OnceLock<Id> = OnceLock::new();
    if stored != 0 {
        stored
    } else {
        *DEFAULT_MODEL.get_or_init(|| string::make(LIGHTING_MODEL_BLINN))
    }
}

extern "C" fn material_set_lighting_model(this: Id, _: Sel, model: Id) {
    property_set_object(this, "scnMatLightingModel", model);
}

extern "C" fn material_diffuse(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatDiffuse")
}
extern "C" fn material_ambient(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatAmbient")
}
extern "C" fn material_specular(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatSpecular")
}
extern "C" fn material_emission(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatEmission")
}
extern "C" fn material_transparent(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatTransparent")
}
extern "C" fn material_reflective(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatReflective")
}
extern "C" fn material_multiply(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatMultiply")
}
extern "C" fn material_normal(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatNormal")
}
extern "C" fn material_ambient_occlusion(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatAmbientOcclusion")
}
extern "C" fn material_self_illumination(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatSelfIllumination")
}
extern "C" fn material_metalness(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatMetalness")
}
extern "C" fn material_displacement(this: Id, _: Sel) -> Id {
    lazy_material_property(this, DISPLACEMENT)
}
extern "C" fn material_roughness(this: Id, _: Sel) -> Id {
    lazy_material_property(this, "scnMatRoughness")
}

extern "C" fn material_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = runtime::alloc_instance(runtime::class_named("SCNMaterial"));
    for key in [
        "scnMatName",
        "scnMatLightingModel",
        "scnMatProgram",
        "scnMatShaderModifiers",
    ] {
        let value = property_get(this, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(cloned, key, value);
        }
    }
    for key in [
        "scnMatShininess",
        "scnMatTransparency",
        "scnMatLitPerPixel",
        "scnMatDoubleSided",
        "scnMatCullMode",
        "scnMatBlendMode",
        "scnMatWritesDepth",
        "scnMatReadsDepth",
        "scnMatColorMask",
        "scnMatFillMode",
        "fresnelExponent",
    ] {
        if let Some(raw) = property_get(this, key) {
            property_set(cloned, key, raw);
        }
    }
    for slot in [
        "scnMatDiffuse",
        "scnMatAmbient",
        "scnMatSpecular",
        "scnMatEmission",
        "scnMatTransparent",
        "scnMatReflective",
        "scnMatMultiply",
        "scnMatNormal",
        "scnMatAmbientOcclusion",
        "scnMatSelfIllumination",
        "scnMatMetalness",
        "scnMatRoughness",
        DISPLACEMENT,
    ] {
        let existing = property_get(this, slot).unwrap_or(0) as Id;
        if existing != 0 {
            copy_property_slot(existing, lazy_material_property(cloned, slot));
        }
    }
    copy_settings(this, cloned, MATERIAL_SETTINGS);
    cloned
}

/// Gives a copied material property the same contents, strength, filters, wrapping, and transform.
fn copy_property_slot(from: Id, to: Id) {
    // No contents at all are copied too, instead of the first color of a new slot.
    property_set_object(to, "scnPropContents", prop_contents(from, 0));
    for key in [
        "scnPropIntensity",
        "scnPropMinFilter",
        "scnPropMagFilter",
        "scnPropMipFilter",
        "scnPropWrapS",
        "scnPropWrapT",
        "scnPropMappingChannel",
        "scnPropComponents",
    ] {
        if let Some(raw) = property_get(from, key) {
            property_set(to, key, raw);
        }
    }
    prop_set_contents_transform(to, 0, prop_contents_transform(from, 0));
}

//! Secondary SpriteKit nodes: `SKCropNode`, `SKEffectNode`, `SKLightNode`, and `SKReferenceNode`.
//!
//! Used by `sprite_kit::register` and `super::pieces` (`crop_mask_node`). Uses `super::{effects, node}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `crop_mask_node`, `register`, class group registration helpers,
//! property accessors, and factory Objective-C methods.

use super::effects::{is_enabled, note_effect};
use super::node::ensure_node;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Returns `SKCropNode`'s mask node, if set.
pub(super) fn crop_mask_node(crop_node: Id) -> Id {
    property_get(crop_node, "maskNode").unwrap_or(0) as Id
}

/// Registers crop, effect, light, and reference classes.
pub(super) fn register() {
    register_crop_and_effect();
    register_auxiliary_nodes();
}

fn register_crop_and_effect() {
    let crop_class = define_class("SKCropNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        crop_class,
        &[
            ("maskNode", crop_get_mask as usize),
            ("setMaskNode:", crop_set_mask as usize),
        ],
    );

    let effect_class = define_class("SKEffectNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        effect_class,
        &[
            ("filter", effect_filter as usize),
            ("setFilter:", effect_set_filter as usize),
            ("shouldCenterFilter", effect_center_filter as usize),
            ("setShouldCenterFilter:", effect_set_center_filter as usize),
            ("shouldEnableEffects", effect_enabled as usize),
            ("setShouldEnableEffects:", effect_set_enabled as usize),
            ("shouldRasterize", effect_rasterize as usize),
            ("setShouldRasterize:", effect_set_rasterize as usize),
            ("blendMode", effect_blend_mode as usize),
            ("setBlendMode:", effect_set_blend_mode as usize),
            ("shader", effect_shader as usize),
            ("setShader:", effect_set_shader as usize),
            ("attributeValues", effect_attributes as usize),
            ("setAttributeValues:", effect_set_attributes as usize),
        ],
    );
}

fn register_auxiliary_nodes() {
    let light_class = define_class("SKLightNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        light_class,
        &[
            ("isEnabled", light_enabled as usize),
            ("setEnabled:", light_set_enabled as usize),
            ("lightColor", light_color as usize),
            ("setLightColor:", light_set_color as usize),
            ("ambientColor", light_ambient_color as usize),
            ("setAmbientColor:", light_set_ambient_color as usize),
            ("shadowColor", light_shadow_color as usize),
            ("setShadowColor:", light_set_shadow_color as usize),
            ("categoryBitMask", light_category_mask as usize),
            ("setCategoryBitMask:", light_set_category_mask as usize),
            ("falloff", light_falloff as usize),
            ("setFalloff:", light_set_falloff as usize),
        ],
    );

    let reference_class = define_class("SKReferenceNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        reference_class,
        &[
            ("referenceNodeWithFileNamed:", reference_with_file as usize),
            ("referenceNodeWithURL:", reference_with_url as usize),
        ],
    );
    methods(
        reference_class,
        &[
            ("initWithFileNamed:", reference_init_file as usize),
            ("initWithURL:", reference_init_url as usize),
            ("resolveReferenceNode", nothing as usize),
        ],
    );
}

define_property!(crop_get_mask, crop_set_mask, "maskNode", id, 0);
define_property!(
    effect_center_filter,
    effect_set_center_filter,
    "centerFilter",
    bool,
    true
);
define_property!(effect_rasterize, effect_set_rasterize, "rasterize", bool, false);
define_property!(effect_blend_mode, effect_set_blend_mode, "effectBlendMode", isize, 0);
define_property!(effect_attributes, effect_set_attributes, "attributeValues", id, 0);
define_property!(light_enabled, light_set_enabled, "enabled", bool, true);
define_property!(light_color, light_set_color, "lightColor", id, 0);
define_property!(light_ambient_color, light_set_ambient_color, "ambientColor", id, 0);
define_property!(light_shadow_color, light_set_shadow_color, "shadowColor", id, 0);
define_property!(light_falloff, light_set_falloff, "falloff", f64, 1.0);

extern "C" fn light_category_mask(this: Id, _selector: Sel) -> u32 {
    property_get(this, "categoryBitMask").map_or(u32::MAX, |value| value as u32)
}

extern "C" fn light_set_category_mask(this: Id, _selector: Sel, mask: u32) {
    property_set(this, "categoryBitMask", mask as u64);
}

extern "C" fn nothing(_this: Id, _selector: Sel) {}

extern "C" fn reference_with_file(class: Class, _selector: Sel, file: Id) -> Id {
    reference_init_file(runtime::alloc_instance(class), 0, file)
}

extern "C" fn reference_with_url(class: Class, _selector: Sel, url: Id) -> Id {
    reference_init_url(runtime::alloc_instance(class), 0, url)
}

extern "C" fn reference_init_file(this: Id, _selector: Sel, file: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "fileName", file);
    this
}

extern "C" fn reference_init_url(this: Id, _selector: Sel, url: Id) -> Id {
    ensure_node(this);
    property_set_object(this, "url", url);
    this
}

extern "C" fn effect_filter(this: Id, _: Sel) -> Id {
    property_get(this, "filter").unwrap_or(0) as Id
}

extern "C" fn effect_set_filter(this: Id, _: Sel, filter: Id) {
    note_effect();
    property_set_object(this, "filter", filter);
}

extern "C" fn effect_shader(this: Id, _: Sel) -> Id {
    property_get(this, "effectShader").unwrap_or(0) as Id
}

extern "C" fn effect_set_shader(this: Id, _: Sel, shader: Id) {
    note_effect();
    property_set_object(this, "effectShader", shader);
}

extern "C" fn effect_enabled(this: Id, _: Sel) -> bool {
    is_enabled(this)
}

extern "C" fn effect_set_enabled(this: Id, _: Sel, enabled: u8) {
    property_set(this, "enableEffects", u64::from(enabled != 0));
}

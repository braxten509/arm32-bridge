//! Secondary SpriteKit nodes: `SKCropNode`, `SKEffectNode`, and `SKReferenceNode`.
//!
//! Used by `sprite_kit::register` and `super::pieces` (`crop_mask_node`). Uses `super::{effects, node}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `crop_mask_node`, `register`, the two bigger classes,
//! property accessors, and factory Objective-C methods.

use super::effects::{is_enabled, note_effect};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

/// Returns `SKCropNode`'s mask node, if set.
pub(super) fn crop_mask_node(crop_node: Id) -> Id {
    property_get(crop_node, "maskNode").unwrap_or(0) as Id
}

/// Registers crop, effect, and reference classes.
pub(super) fn register() {
    register_crop_and_effect();
    define_class("SKReferenceNode", "SKNode", OBJECT_INSTANCE_SIZE);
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

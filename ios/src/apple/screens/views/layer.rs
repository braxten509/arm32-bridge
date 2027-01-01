//! Base `CALayer` and `CAEAGLLayer` class definitions and core property accessors.
//!
//! Used by `views::mod` (`register`) so every `UIView` can create its backing `CALayer` before
//! `graphics::layers` attaches geometry, compositing, sublayer, and animation methods.
//!
//! Uses `crate::apple::graphics::layers`, `crate::apple::shared::{object, properties, stubs}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, initializer, and stored layer properties.

use super::state::mark_display_pending;
use crate::apple::graphics::layers;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{Id, Sel};

const LAYER_INSTANCE_SIZE: usize = 8;

/// Defines `CALayer` and `CAEAGLLayer` with their base properties.
pub(super) fn register() {
    let layer = define_class("CALayer", "NSObject", LAYER_INSTANCE_SIZE);
    methods(
        layer,
        &[
            ("init", layer_init as usize),
            ("isOpaque", layer_opaque as usize),
            ("setOpaque:", layer_set_opaque as usize),
            ("contentsScale", layer_contents_scale as usize),
            ("setContentsScale:", layer_set_contents_scale as usize),
            ("delegate", layer_delegate as usize),
            ("setDelegate:", layer_set_delegate as usize),
            ("setNeedsDisplay", layer_set_needs_display as usize),
            // Geometry, looks, sublayers and animations live in graphics::layers.
        ],
    );
    let eagl_layer = define_class("CAEAGLLayer", "CALayer", LAYER_INSTANCE_SIZE);
    methods(
        eagl_layer,
        &[
            ("drawableProperties", layer_drawable_properties as usize),
            ("setDrawableProperties:", layer_set_drawable_properties as usize),
        ],
    );
}

extern "C" fn layer_set_needs_display(this: Id, _: Sel) {
    property_set(this, "layerNeedsDisplay", 1);
    mark_display_pending();
}

extern "C" fn layer_init(this: Id, _selector: Sel) -> Id {
    layers::created(this);
    this
}

define_property!(layer_opaque, layer_set_opaque, "opaque", bool, false);
define_property!(
    layer_drawable_properties,
    layer_set_drawable_properties,
    "drawableProperties",
    id,
    0
);
define_property!(
    layer_contents_scale,
    layer_set_contents_scale,
    "contentsScale",
    f64,
    1.0
);
define_property!(layer_delegate, layer_set_delegate, "delegate", assign, 0);

//! `UISlider` value clamping, range bounds, and track/thumb tint properties.
//!
//! Used by `super::register` during UIKit control setup so games can configure and read
//! `UISlider` state without drawing or touch-dragging a slider yet.
//!
//! Uses `super::helpers`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: default value constants, `register`, property accessors, and slider
//! value/range Objective-C methods.

use super::helpers::view_class;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{Id, Sel};

const DEFAULT_SLIDER_MIN: f32 = 0.0;
const DEFAULT_SLIDER_MAX: f32 = 1.0;

/// Registers the `UISlider` class and its value, range, and appearance methods.
pub(super) fn register() {
    let slider = view_class("UISlider", "UIControl");
    methods(
        slider,
        &[
            ("value", slider_value as usize),
            ("setValue:", slider_set_value as usize),
            ("setValue:animated:", slider_set_value_animated as usize),
            ("minimumValue", slider_minimum as usize),
            ("setMinimumValue:", slider_set_minimum as usize),
            ("maximumValue", slider_maximum as usize),
            ("setMaximumValue:", slider_set_maximum as usize),
            ("isContinuous", slider_continuous as usize),
            ("setContinuous:", slider_set_continuous as usize),
            ("minimumTrackTintColor", slider_minimum_tint as usize),
            ("setMinimumTrackTintColor:", slider_set_minimum_tint as usize),
            ("maximumTrackTintColor", slider_maximum_tint as usize),
            ("setMaximumTrackTintColor:", slider_set_maximum_tint as usize),
            ("thumbTintColor", slider_thumb_tint as usize),
            ("setThumbTintColor:", slider_set_thumb_tint as usize),
        ],
    );
}

define_property!(slider_continuous, slider_set_continuous, "continuous", bool, true);
define_property!(
    slider_minimum_tint,
    slider_set_minimum_tint,
    "minimumTrackTintColor",
    id,
    0
);
define_property!(
    slider_maximum_tint,
    slider_set_maximum_tint,
    "maximumTrackTintColor",
    id,
    0
);
define_property!(slider_thumb_tint, slider_set_thumb_tint, "thumbTintColor", id, 0);

fn slider_get(this: Id, key: &'static str, default: f32) -> f32 {
    property_get(this, key).map_or(default, |bits| f32::from_bits(bits as u32))
}

fn slider_put(this: Id, key: &'static str, value: f32) {
    property_set(this, key, value.to_bits() as u64);
}

extern "C" fn slider_value(this: Id, _: Sel) -> f32 {
    slider_get(this, "sliderValue", DEFAULT_SLIDER_MIN)
}

extern "C" fn slider_set_value(this: Id, _: Sel, value: f32) {
    let (low, high) = (
        slider_get(this, "sliderMinimum", DEFAULT_SLIDER_MIN),
        slider_get(this, "sliderMaximum", DEFAULT_SLIDER_MAX),
    );
    slider_put(this, "sliderValue", value.min(high).max(low));
}

extern "C" fn slider_set_value_animated(this: Id, selector: Sel, value: f32, _animated: u8) {
    slider_set_value(this, selector, value);
}

extern "C" fn slider_minimum(this: Id, _: Sel) -> f32 {
    slider_get(this, "sliderMinimum", DEFAULT_SLIDER_MIN)
}

/// Updates the slider minimum and clamps the current value inside the new range.
extern "C" fn slider_set_minimum(this: Id, selector: Sel, value: f32) {
    slider_put(this, "sliderMinimum", value);
    slider_set_value(this, selector, slider_value(this, selector));
}

extern "C" fn slider_maximum(this: Id, _: Sel) -> f32 {
    slider_get(this, "sliderMaximum", DEFAULT_SLIDER_MAX)
}

/// Updates the slider maximum and clamps the current value inside the new range.
extern "C" fn slider_set_maximum(this: Id, selector: Sel, value: f32) {
    slider_put(this, "sliderMaximum", value);
    slider_set_value(this, selector, slider_value(this, selector));
}

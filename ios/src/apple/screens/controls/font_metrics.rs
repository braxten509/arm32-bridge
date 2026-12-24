//! `UIFontMetrics`: scales fonts and lengths for the reader's text size.
//!
//! Used by `super::register`. Uses `super::{fonts, helpers}`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.
//!
//! The text size here is always the default one (Large), so fonts and lengths come back at their
//! own size, only held under a maximum where one is asked for.

use super::fonts::{font, font_name_and_size};
use super::helpers::{get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_held;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `UIFontMetrics`.
pub(super) fn register() {
    let class = define_class("UIFontMetrics", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("defaultMetrics", default_metrics as usize),
            ("metricsForTextStyle:", metrics_for_style as usize),
        ],
    );
    methods(
        class,
        &[
            ("initForTextStyle:", init_for_style as usize),
            ("textStyle", text_style as usize),
            ("scaledFontForFont:", scaled_font as usize),
            ("scaledFontForFont:maximumPointSize:", scaled_font_capped as usize),
            (
                "scaledFontForFont:compatibleWithTraitCollection:",
                scaled_font_for_traits as usize,
            ),
            (
                "scaledFontForFont:maximumPointSize:compatibleWithTraitCollection:",
                scaled_font_capped_for_traits as usize,
            ),
            ("scaledValueForValue:", scaled_value as usize),
            (
                "scaledValueForValue:compatibleWithTraitCollection:",
                scaled_value_for_traits as usize,
            ),
        ],
    );
}

fn metrics(class: Class, style: Id) -> Id {
    let this = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_held(this, "textStyle", style);
    runtime::send(this, "autorelease", &[])
}

extern "C" fn default_metrics(class: Class, _: Sel) -> Id {
    metrics(class, 0)
}

extern "C" fn metrics_for_style(class: Class, _: Sel, style: Id) -> Id {
    metrics(class, style)
}

extern "C" fn init_for_style(this: Id, _: Sel, style: Id) -> Id {
    property_set_held(this, "textStyle", style);
    this
}

extern "C" fn text_style(this: Id, _: Sel) -> Id {
    get_id(this, "textStyle")
}

extern "C" fn scaled_font(_this: Id, _: Sel, original: Id) -> Id {
    original
}

/// The font, no larger than `maximum` points (0 sets no limit).
extern "C" fn scaled_font_capped(_this: Id, _: Sel, original: Id, maximum: f64) -> Id {
    let (name, size) = font_name_and_size(original);
    if original != 0 && maximum > 0.0 && size > maximum {
        font(&name, maximum)
    } else {
        original
    }
}

extern "C" fn scaled_font_for_traits(_this: Id, _: Sel, original: Id, _traits: Id) -> Id {
    original
}

extern "C" fn scaled_font_capped_for_traits(this: Id, selector: Sel, original: Id, maximum: f64, _traits: Id) -> Id {
    scaled_font_capped(this, selector, original, maximum)
}

extern "C" fn scaled_value(_this: Id, _: Sel, value: f64) -> f64 {
    value
}

extern "C" fn scaled_value_for_traits(_this: Id, _: Sel, value: f64, _traits: Id) -> f64 {
    value
}

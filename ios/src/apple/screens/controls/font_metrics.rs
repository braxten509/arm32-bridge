//! `UIFontMetrics`: scales fonts and lengths for the reader's text size.
//!
//! Used by `super::register`. Uses `super::{fonts, helpers}`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.
//!
//! The device's own text size is always the default one (Large): only a trait collection that asks for
//! another makes fonts and lengths grow or shrink.

use super::dynamic_type::growth;
use super::fonts::{font, font_name_and_size};
use super::helpers::{get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::views::screen_points;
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
extern "C" fn scaled_font_capped(this: Id, selector: Sel, original: Id, maximum: f64) -> Id {
    scaled_font_capped_for_traits(this, selector, original, maximum, 0)
}

extern "C" fn scaled_font_for_traits(this: Id, selector: Sel, original: Id, traits: Id) -> Id {
    scaled_font_capped_for_traits(this, selector, original, 0.0, traits)
}

/// Scaled fonts get whole sizes; one that does not grow stays as it is.
extern "C" fn scaled_font_capped_for_traits(this: Id, _: Sel, original: Id, maximum: f64, traits: Id) -> Id {
    if original == 0 {
        return 0;
    }
    let (name, size) = font_name_and_size(original);
    let growth = growth(get_id(this, "textStyle"), traits);
    let mut wanted = if growth == 1.0 { size } else { (size * growth).round() };
    if maximum > 0.0 {
        wanted = wanted.min(maximum);
    }
    if wanted == size {
        original
    } else {
        font(&name, wanted)
    }
}

extern "C" fn scaled_value(this: Id, selector: Sel, value: f64) -> f64 {
    scaled_value_for_traits(this, selector, value, 0)
}

/// The length, on the screen's whole pixels.
extern "C" fn scaled_value_for_traits(this: Id, _: Sel, value: f64, traits: Id) -> f64 {
    let scale = screen_points().2.max(1.0);
    (value * growth(get_id(this, "textStyle"), traits) * scale).round() / scale
}

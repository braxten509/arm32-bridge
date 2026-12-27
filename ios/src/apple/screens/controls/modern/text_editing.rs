//! Typing by program into text fields and text views (`insertText:`, `deleteBackward`, …), and `UIFont`'s newer makers.
//!
//! Used by `super::register`. Uses `screens::typing`, `controls::{dynamic_type, fonts, helpers}`,
//! `core_data::{collections, string}`, `graphics::drawing`, `shared::{object, counted}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, typing, the text's usual look, and fonts.

use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{with_even_digits, Design, SystemFace, Width};
use crate::apple::screens::controls::dynamic_type::face_for_weight;
use crate::apple::screens::controls::fonts::font;
use crate::apple::screens::controls::helpers::{get_id, text_of};
use crate::apple::screens::typing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register() {
    typing::register_text_editing();
    for class in ["UITextField", "UITextView"] {
        methods(runtime::class_named(class), &[("hasText", has_text as usize)]);
    }
    methods(
        runtime::class_named("UITextField"),
        &[
            ("defaultTextAttributes", usual_look as usize),
            ("setDefaultTextAttributes:", set_usual_look as usize),
        ],
    );
    class_methods(
        runtime::class_named("UIFont"),
        &[
            ("systemFontOfSize:weight:width:", font_of_width as usize),
            ("monospacedDigitSystemFontOfSize:weight:", even_digits_font as usize),
            ("monospacedSystemFontOfSize:weight:", even_font as usize),
        ],
    );
}

extern "C" fn has_text(this: Id, _: Sel) -> bool {
    !string::get(runtime::send(this, "text", &[])).is_empty()
}

// ----- The usual look of a text field -----

const FONT: &str = "NSFont";
const COLOR: &str = "NSColor";

extern "C" fn usual_look(this: Id, _: Sel) -> Id {
    if let Some(kept) = property_get(this, "defaultTextAttributes").filter(|&kept| kept != 0) {
        return kept as Id;
    }
    let look = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    for (key, part) in [(FONT, "font"), (COLOR, "textColor")] {
        let value = runtime::send(this, part, &[]);
        if value != 0 {
            let key = counted::autorelease(string::make(key));
            runtime::send(look, "setObject:forKey:", &[value, key]);
        }
    }
    look
}

extern "C" fn set_usual_look(this: Id, _: Sel, look: Id) {
    let copy = match look {
        0 => 0,
        look => runtime::send(look, "copy", &[]),
    };
    property_set_object(this, "defaultTextAttributes", copy);
    counted::release(copy);
    if look == 0 {
        return;
    }
    for (key, setter) in [(FONT, "setFont:"), (COLOR, "setTextColor:")] {
        let key = counted::autorelease(string::make(key));
        let value = runtime::send(look, "objectForKey:", &[key]);
        if value != 0 {
            runtime::send(this, setter, &[value]);
        }
    }
}

// ----- Fonts -----

extern "C" fn system_font(class: Class, _: Sel, size: f64, weight: f64) -> Id {
    let selector = runtime::sel("systemFontOfSize:weight:");
    let Some(found) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(found) };
    make(class, selector, size, weight)
}

/// `UIFontWidth`'s values, with the width of letters each stands for.
const WIDTHS: [(f64, Width); 4] = [
    (-0.3, Width::Compressed),
    (-0.2, Width::Condensed),
    (0.0, Width::Standard),
    (0.2, Width::Expanded),
];

extern "C" fn font_of_width(class: Class, selector: Sel, size: f64, weight: f64, width: f64) -> Id {
    let distance = |listed: f64| (listed - width).abs();
    let nearest = WIDTHS
        .iter()
        .min_by(|left, right| distance(left.0).total_cmp(&distance(right.0)));
    match nearest {
        Some(&(_, width)) if width != Width::Standard => {
            let face = SystemFace {
                width,
                ..face_for_weight(weight)
            };
            font(&face.name(), size)
        }
        _ => system_font(class, selector, size, weight),
    }
}

/// The system's letters with digits that are all as wide as each other, so that a clock's text stands still.
extern "C" fn even_digits_font(class: Class, selector: Sel, size: f64, weight: f64) -> Id {
    let plain = system_font(class, selector, size, weight);
    font(&with_even_digits(&text_of(get_id(plain, "fontName")), true), size)
}

/// Letters that are all as wide as each other.
extern "C" fn even_font(class: Class, selector: Sel, size: f64, weight: f64) -> Id {
    let plain = text_of(get_id(system_font(class, selector, size, weight), "fontName"));
    let face = SystemFace::of_name(&plain).unwrap_or(SystemFace::REGULAR);
    font(&face.designed(Design::Monospaced).name(), size)
}

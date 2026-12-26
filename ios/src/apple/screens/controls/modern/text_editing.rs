//! Typing by program into text fields and text views (`insertText:`, `deleteBackward`, …), and `UIFont`'s newer makers.
//!
//! Used by `super::register`. Uses `screens::typing`, `core_data::{collections, string}`,
//! `shared::{object, counted}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, typing, the text's usual look, and fonts.

use crate::apple::core_data::string;
use crate::apple::screens::typing;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register() {
    typing::register_text_editing();
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("hasText", has_text as usize),
                ("select:", nothing_for_sender as usize),
                ("markedTextRange", nothing as usize),
            ],
        );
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
            (
                "preferredFontForTextStyle:compatibleWithTraitCollection:",
                preferred_font as usize,
            ),
            ("systemFontOfSize:weight:width:", font_of_width as usize),
            ("monospacedDigitSystemFontOfSize:weight:", system_font as usize),
            ("monospacedSystemFontOfSize:weight:", even_font as usize),
        ],
    );
}

extern "C" fn nothing(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn nothing_for_sender(_: Id, _: Sel, _sender: Id) {}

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

extern "C" fn preferred_font(class: Class, _: Sel, style: Id, _traits: Id) -> Id {
    runtime::send(class, "preferredFontForTextStyle:", &[style])
}

extern "C" fn system_font(class: Class, _: Sel, size: f64, weight: f64) -> Id {
    let selector = runtime::sel("systemFontOfSize:weight:");
    let Some(found) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(found) };
    make(class, selector, size, weight)
}

extern "C" fn font_of_width(class: Class, selector: Sel, size: f64, weight: f64, _width: f64) -> Id {
    system_font(class, selector, size, weight)
}

/// Letters that are all as wide as each other.
extern "C" fn even_font(class: Class, _: Sel, size: f64, weight: f64) -> Id {
    /// From `UIFontWeightSemibold` on.
    const BOLD_FROM: f64 = 0.3;
    let name = if weight >= BOLD_FROM { "Courier-Bold" } else { "Courier" };
    let name = counted::autorelease(string::make(name));
    let selector = runtime::sel("fontWithName:size:");
    let Some(found) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, Id, f64) -> Id = unsafe { std::mem::transmute(found) };
    make(class, selector, name, size)
}

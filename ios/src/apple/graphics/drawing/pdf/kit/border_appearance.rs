//! PDFKit `PDFBorder` and `PDFAppearanceCharacteristics` helper classes.
//!
//! Used by `super::register`. Stores annotation border width, style, dash pattern, and widget
//! appearance colors, rotation, and button captions.
//!
//! Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `PDFBorder` methods, and `PDFAppearanceCharacteristics`
//! methods.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// Registers `PDFBorder` and `PDFAppearanceCharacteristics`.
pub(super) fn register() {
    let border = define_class("PDFBorder", "NSObject", INSTANCE_SIZE);
    methods(
        border,
        &[
            ("style", border_style as usize),
            ("setStyle:", border_set_style as usize),
            ("lineWidth", border_width as usize),
            ("setLineWidth:", border_set_width as usize),
            ("dashPattern", border_dash as usize),
            ("setDashPattern:", border_set_dash as usize),
            ("borderKeyValues", border_key_values as usize),
        ],
    );

    let appearance = define_class("PDFAppearanceCharacteristics", "NSObject", INSTANCE_SIZE);
    methods(
        appearance,
        &[
            ("controlType", appearance_control as usize),
            ("setControlType:", appearance_set_control as usize),
            ("backgroundColor", appearance_bg as usize),
            ("setBackgroundColor:", appearance_set_bg as usize),
            ("borderColor", appearance_border as usize),
            ("setBorderColor:", appearance_set_border as usize),
            ("rotation", appearance_rotation as usize),
            ("setRotation:", appearance_set_rotation as usize),
            ("caption", appearance_caption as usize),
            ("setCaption:", appearance_set_caption as usize),
            ("rolloverCaption", appearance_rollover as usize),
            ("setRolloverCaption:", appearance_set_rollover as usize),
            ("downCaption", appearance_down as usize),
            ("setDownCaption:", appearance_set_down as usize),
            ("appearanceCharacteristicsKeyValues", appearance_key_values as usize),
        ],
    );
}

// ----- PDFBorder & PDFAppearanceCharacteristics -----

extern "C" fn border_style(this: Id, _: Sel) -> isize {
    property_get(this, "pdfBorderStyle").unwrap_or(0) as isize
}

extern "C" fn border_set_style(this: Id, _: Sel, style: isize) {
    property_set(this, "pdfBorderStyle", style as u64);
}

extern "C" fn border_width(this: Id, _: Sel) -> f64 {
    property_get(this, "pdfBorderWidth").map_or(1.0, f64::from_bits)
}

extern "C" fn border_set_width(this: Id, _: Sel, width: f64) {
    property_set(this, "pdfBorderWidth", width.to_bits());
}

extern "C" fn border_dash(this: Id, _: Sel) -> Id {
    property_get(this, "pdfBorderDash").unwrap_or(0) as Id
}

extern "C" fn border_set_dash(this: Id, _: Sel, dash: Id) {
    property_set_object(this, "pdfBorderDash", dash);
}

extern "C" fn border_key_values(this: Id, _: Sel) -> Id {
    collections::dictionary_from(&[(string::make("W"), collections::number_float(border_width(this, 0)))])
}

extern "C" fn appearance_control(this: Id, _: Sel) -> isize {
    property_get(this, "pdfAppControl").unwrap_or(0) as isize
}

extern "C" fn appearance_set_control(this: Id, _: Sel, control: isize) {
    property_set(this, "pdfAppControl", control as u64);
}

extern "C" fn appearance_bg(this: Id, _: Sel) -> Id {
    property_get(this, "pdfAppBg").unwrap_or(0) as Id
}

extern "C" fn appearance_set_bg(this: Id, _: Sel, color: Id) {
    property_set_object(this, "pdfAppBg", color);
}

extern "C" fn appearance_border(this: Id, _: Sel) -> Id {
    property_get(this, "pdfAppBorder").unwrap_or(0) as Id
}

extern "C" fn appearance_set_border(this: Id, _: Sel, color: Id) {
    property_set_object(this, "pdfAppBorder", color);
}

extern "C" fn appearance_rotation(this: Id, _: Sel) -> isize {
    property_get(this, "pdfAppRotation").unwrap_or(0) as isize
}

extern "C" fn appearance_set_rotation(this: Id, _: Sel, rotation: isize) {
    property_set(this, "pdfAppRotation", rotation as u64);
}

extern "C" fn appearance_caption(this: Id, _: Sel) -> Id {
    property_get(this, "pdfAppCaption").unwrap_or(0) as Id
}

extern "C" fn appearance_set_caption(this: Id, _: Sel, value: Id) {
    property_set_object(this, "pdfAppCaption", value);
}

extern "C" fn appearance_rollover(this: Id, _: Sel) -> Id {
    property_get(this, "pdfAppRollover").unwrap_or(0) as Id
}

extern "C" fn appearance_set_rollover(this: Id, _: Sel, value: Id) {
    property_set_object(this, "pdfAppRollover", value);
}

extern "C" fn appearance_down(this: Id, _: Sel) -> Id {
    property_get(this, "pdfAppDown").unwrap_or(0) as Id
}

extern "C" fn appearance_set_down(this: Id, _: Sel, value: Id) {
    property_set_object(this, "pdfAppDown", value);
}

extern "C" fn appearance_key_values(_this: Id, _: Sel) -> Id {
    collections::dictionary_from(&[])
}

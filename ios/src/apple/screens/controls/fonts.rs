//! `UIFont` objects, font metrics, and UIKit-compatible text size estimation.
//!
//! Used by sibling control modules (`labels`, `buttons`, `button_layout`, `text_inputs`,
//! `alert_drawing`), `screens::{pickers, storyboard, tables, typing}`, and `graphics::drawing`.
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: font name and metric constants, public font lookup and text-measuring
//! helpers, `register`, and `UIFont` Objective-C class and instance methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{get_float, get_id, set_float, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const SYSTEM_FONT: &str = ".HelveticaNeueInterface-Regular";
pub(super) const BOLD_FONT: &str = ".HelveticaNeueInterface-MediumP4";
pub(super) const ITALIC_FONT: &str = ".HelveticaNeueInterface-Italic";

const LETTER_WIDTH_NUMERATOR: f64 = 11.0;
const LETTER_WIDTH_DENOMINATOR: f64 = 20.0;
const LINE_HEIGHT_NUMERATOR: f64 = 6.0;
const LINE_HEIGHT_DENOMINATOR: f64 = 5.0;
const DEFAULT_FONT_SIZE: f64 = 17.0;
const DEFAULT_NAMED_FONT_SIZE: f64 = 12.0;
const SYSTEM_FONT_SIZE: f64 = 14.0;
const LABEL_FONT_SIZE: f64 = 17.0;
const BUTTON_FONT_SIZE: f64 = 18.0;
const SMALL_SYSTEM_FONT_SIZE: f64 = 12.0;
const LINE_HEIGHT_RATIO: f64 = 1.2;
const ASCENDER_RATIO: f64 = 0.952;
const DESCENDER_RATIO: f64 = -0.213;
const CAP_HEIGHT_RATIO: f64 = 0.714;
const X_HEIGHT_RATIO: f64 = 0.517;
const SYMBOLIC_TRAIT_ITALIC: isize = 1;
const SYMBOLIC_TRAIT_BOLD: isize = 2;

/// Estimates how big `text` is in the system font, in points, for labels and buttons.
///
/// Uses Helvetica's average letter width (0.55 em) and line height (1.2 em), wrapped at
/// `max_width` and capped at `max_lines` (`0` for unlimited), rounded up like UIKit.
pub fn text_size(text: &str, point_size: f64, max_width: f64, max_lines: usize) -> Size {
    // Written as fractions so whole sizes give whole numbers without 0.55 drift.
    let letter = point_size * LETTER_WIDTH_NUMERATOR / LETTER_WIDTH_DENOMINATOR;
    let line_height = (point_size * LINE_HEIGHT_NUMERATOR / LINE_HEIGHT_DENOMINATOR).ceil();
    let mut widest: f64 = 0.0;
    let mut lines = 0usize;
    for paragraph in text.split(['\n', '\u{2028}', '\u{2029}']) {
        let width = paragraph.chars().count() as f64 * letter;
        if max_width.is_finite() && max_width > 0.0 && width > max_width {
            lines += (width / max_width).ceil() as usize;
            widest = widest.max(max_width);
        } else {
            lines += 1;
            widest = widest.max(width);
        }
    }
    if max_lines > 0 {
        lines = lines.min(max_lines);
    }
    if text.is_empty() {
        return Size {
            width: 0.0,
            height: 0.0,
        };
    }
    Size {
        width: widest.ceil(),
        height: lines as f64 * line_height,
    }
}

/// Returns a cached `UIFont` instance for `(name, size)`.
pub fn font(name: &str, size: f64) -> Id {
    static FONTS: Mutex<Option<HashMap<(String, u64), usize>>> = Mutex::new(None);
    let key = (name.to_string(), size.to_bits());
    if let Some(&cached) = FONTS.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return cached;
    }
    let object = runtime::alloc_instance(runtime::class_named("UIFont"));
    property_set(object, "fontName", string::make(name) as u64);
    set_float(object, "pointSize", size);
    FONTS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, object);
    object
}

/// Returns the system font matching `UIFontDescriptor` symbolic traits (1 italic, 2 bold).
pub fn system_font(traits: isize, size: f64) -> Id {
    if traits & SYMBOLIC_TRAIT_BOLD != 0 {
        font(BOLD_FONT, size)
    } else if traits & SYMBOLIC_TRAIT_ITALIC != 0 {
        font(ITALIC_FONT, size)
    } else {
        font(SYSTEM_FONT, size)
    }
}

/// Returns a `UIFont`'s name and point size, defaulting to the 17-point system font for nil.
pub fn font_name_and_size(font_object: Id) -> (String, f64) {
    let name = if font_object == 0 {
        String::new()
    } else {
        text_of(get_id(font_object, "fontName"))
    };
    (
        if name.is_empty() { SYSTEM_FONT.to_string() } else { name },
        font_size(font_object),
    )
}

/// Returns `font_object`'s stored point size, or 17.0 when nil or unset.
pub(super) fn font_size(font_object: Id) -> f64 {
    if font_object == 0 {
        DEFAULT_FONT_SIZE
    } else {
        get_float(font_object, "pointSize", DEFAULT_FONT_SIZE)
    }
}

/// Registers the `UIFont` class and all its class and instance methods.
pub(super) fn register() {
    let font_class = define_class("UIFont", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        font_class,
        &[
            ("systemFontOfSize:", font_system as usize),
            ("boldSystemFontOfSize:", font_bold as usize),
            ("italicSystemFontOfSize:", font_italic as usize),
            ("fontWithName:size:", font_named as usize),
            ("fontWithDescriptor:size:", font_with_descriptor as usize),
            ("systemFontSize", font_system_size as usize),
            ("labelFontSize", font_label_size as usize),
            ("buttonFontSize", font_button_size as usize),
            ("smallSystemFontSize", font_small_size as usize),
            ("familyNames", font_family_names as usize),
            ("fontNamesForFamilyName:", font_names_for_family as usize),
        ],
    );
    methods(
        font_class,
        &[
            ("fontWithSize:", font_with_size as usize),
            ("fontDescriptor", font_descriptor as usize),
            ("pointSize", font_point_size as usize),
            ("fontName", font_name as usize),
            ("familyName", font_family as usize),
            ("lineHeight", font_line_height as usize),
            ("leading", font_leading as usize),
            ("ascender", font_ascender as usize),
            ("descender", font_descender as usize),
            ("capHeight", font_cap_height as usize),
            ("xHeight", font_x_height as usize),
        ],
    );
}

extern "C" fn font_system(_: Class, _: Sel, size: f64) -> Id {
    font(SYSTEM_FONT, size)
}

extern "C" fn font_bold(_: Class, _: Sel, size: f64) -> Id {
    font(BOLD_FONT, size)
}

extern "C" fn font_italic(_: Class, _: Sel, size: f64) -> Id {
    font(ITALIC_FONT, size)
}

extern "C" fn font_named(_: Class, _: Sel, name: Id, size: f64) -> Id {
    if name == 0 {
        return 0;
    }
    font(
        &string::get(name),
        if size > 0.0 { size } else { DEFAULT_NAMED_FONT_SIZE },
    )
}

extern "C" fn font_with_descriptor(_: Class, _: Sel, descriptor: Id, size: f64) -> Id {
    super::font_descriptor::font_from_descriptor(descriptor, size)
}

extern "C" fn font_system_size(_: Class, _: Sel) -> f64 {
    SYSTEM_FONT_SIZE
}

extern "C" fn font_label_size(_: Class, _: Sel) -> f64 {
    LABEL_FONT_SIZE
}

extern "C" fn font_button_size(_: Class, _: Sel) -> f64 {
    BUTTON_FONT_SIZE
}

extern "C" fn font_small_size(_: Class, _: Sel) -> f64 {
    SMALL_SYSTEM_FONT_SIZE
}

extern "C" fn font_family_names(_: Class, _: Sel) -> Id {
    collections::array_from(&[string::make("Helvetica Neue"), string::make("Helvetica")])
}

extern "C" fn font_names_for_family(_: Class, _: Sel, _family: Id) -> Id {
    collections::array_from(&[])
}

extern "C" fn font_with_size(this: Id, _: Sel, size: f64) -> Id {
    font(&text_of(get_id(this, "fontName")), size)
}

extern "C" fn font_descriptor(this: Id, _: Sel) -> Id {
    let (name, size) = font_name_and_size(this);
    super::font_descriptor::descriptor_for_font(&name, size)
}

extern "C" fn font_point_size(this: Id, _: Sel) -> f64 {
    font_size(this)
}

extern "C" fn font_name(this: Id, _: Sel) -> Id {
    get_id(this, "fontName")
}

extern "C" fn font_family(this: Id, _: Sel) -> Id {
    let name = text_of(get_id(this, "fontName"));
    string::make(if name.starts_with('.') {
        ".Helvetica Neue Interface"
    } else {
        name.split('-').next().unwrap_or("")
    })
}

extern "C" fn font_line_height(this: Id, _: Sel) -> f64 {
    font_size(this) * LINE_HEIGHT_RATIO
}

/// Returns `UIFont`'s leading, which is only the extra gap between lines.
///
/// Computed from `lineHeight = ascender - descender + leading`, clamped at zero.
extern "C" fn font_leading(this: Id, selector: Sel) -> f64 {
    (font_line_height(this, selector) - (font_ascender(this, selector) - font_descender(this, selector))).max(0.0)
}

pub(super) extern "C" fn font_ascender(this: Id, _: Sel) -> f64 {
    font_size(this) * ASCENDER_RATIO
}

extern "C" fn font_descender(this: Id, _: Sel) -> f64 {
    font_size(this) * DESCENDER_RATIO
}

extern "C" fn font_cap_height(this: Id, _: Sel) -> f64 {
    font_size(this) * CAP_HEIGHT_RATIO
}

extern "C" fn font_x_height(this: Id, _: Sel) -> f64 {
    font_size(this) * X_HEIGHT_RATIO
}

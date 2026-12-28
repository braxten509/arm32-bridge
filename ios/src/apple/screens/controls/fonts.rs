//! `UIFont` objects, font metrics, and text sizes measured as UIKit rounds them.
//!
//! Used by sibling control modules (`labels`, `buttons`, `button_layout`, `text_inputs`,
//! `alert_drawing`), `screens::{pickers, storyboard, tables, typing}`, and `graphics::drawing`.
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::{drawing, geometry}`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: font name and size constants, public font lookup and text-measuring
//! helpers, `register`, and `UIFont` Objective-C class and instance methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{get_float, get_id, set_float, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    all_available_fonts, families, family_of, font_measures, names_in, plain_name, text_box, Measures, SystemFace,
    BOLD_TRAIT, ITALIC_TRAIT,
};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

pub(super) const SYSTEM_FONT: &str = ".HelveticaNeueInterface-Regular";
pub(super) const MEDIUM_FONT: &str = ".HelveticaNeueInterface-Medium";
pub(super) const BOLD_FONT: &str = ".HelveticaNeueInterface-MediumP4";
pub(super) const ITALIC_FONT: &str = ".HelveticaNeueInterface-Italic";
const SFUI_SDK_MAJOR: u32 = 13;

/// `NSLineBreakByTruncatingTail`.
const TAIL_TRUNCATION: isize = 4;
const DEFAULT_FONT_SIZE: f64 = 17.0;
const DEFAULT_NAMED_FONT_SIZE: f64 = 12.0;
const SYSTEM_FONT_SIZE: f64 = 14.0;
const LABEL_FONT_SIZE: f64 = 17.0;
const BUTTON_FONT_SIZE: f64 = 18.0;
const SMALL_SYSTEM_FONT_SIZE: f64 = 12.0;

/// How big `text` is in the font object `font` (0: the system font), in points, rounded up like UIKit.
///
/// Measures the real letters, as drawing them does, wrapped at `max_width` and capped at
/// `max_lines` (`0` for unlimited).
pub fn text_size(text: &str, font: Id, max_width: f64, max_lines: usize) -> Size {
    let (width, height) = text_box(
        text,
        &font_name_and_size(font),
        max_width,
        max_lines as isize,
        TAIL_TRUNCATION,
    );
    Size { width, height }
}

/// Maps legacy internal system font names to their iOS 13+ `.SFUI-*` names when running on iOS 13+.
pub(super) fn system_font_name(name: &str) -> &str {
    if !built_with_sdk_at_least(SFUI_SDK_MAJOR) {
        return name;
    }
    match name {
        ".HelveticaNeueInterface-UltraLight" => ".SFUI-Ultralight",
        ".HelveticaNeueInterface-Thin" => ".SFUI-Thin",
        ".HelveticaNeueInterface-Light" => ".SFUI-Light",
        ".HelveticaNeueInterface-Regular" => ".SFUI-Regular",
        ".HelveticaNeueInterface-Medium" => ".SFUI-Medium",
        ".HelveticaNeueInterface-MediumP4" => ".SFUI-Semibold",
        ".HelveticaNeueInterface-Bold" => ".SFUI-Bold",
        ".HelveticaNeueInterface-Heavy" => ".SFUI-Heavy",
        ".HelveticaNeueInterface-Black" => ".SFUI-Black",
        ".HelveticaNeueInterface-Italic" => ".SFUI-RegularItalic",
        other => other,
    }
}

/// The name a program knows a face of the system's font by, old or new with the kit it was built with.
pub(crate) fn system_face_name(face: SystemFace) -> String {
    if built_with_sdk_at_least(SFUI_SDK_MAJOR) {
        face.name()
    } else {
        face.old_name()
    }
}

/// The names of the system's plain and bold font.
pub(crate) fn system_font_names() -> (&'static str, &'static str) {
    (system_font_name(SYSTEM_FONT), system_font_name(BOLD_FONT))
}

/// Returns a cached `UIFont` instance for `(name, size)`.
pub fn font(name: &str, size: f64) -> Id {
    font_with_style(name, size, "")
}

/// Returns a cached `UIFont` instance for `(name, size)` carrying an optional Dynamic Type text style.
pub(super) fn font_with_style(name: &str, size: f64, text_style: &str) -> Id {
    font_exact(system_font_name(name), size, text_style)
}

/// Returns a cached `UIFont` instance keeping `name` verbatim (used by `+fontWithName:size:`).
fn font_exact(name: &str, size: f64, text_style: &str) -> Id {
    static FONTS: Mutex<Option<HashMap<(String, u64, String), usize>>> = Mutex::new(None);
    let key = (name.to_string(), size.to_bits(), text_style.to_string());
    if let Some(&cached) = FONTS.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return cached;
    }
    let object = runtime::alloc_instance(runtime::class_named("UIFont"));
    property_set(object, "fontName", string::make(name) as u64);
    set_float(object, "pointSize", size);
    if !text_style.is_empty() {
        property_set(object, "textStyle", string::make(text_style) as u64);
    }
    FONTS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, object);
    object
}

/// Returns the system font matching `UIFontDescriptor` symbolic traits (1 italic, 2 bold).
pub fn system_font(traits: isize, size: f64) -> Id {
    match traits as u32 & (BOLD_TRAIT | ITALIC_TRAIT) {
        0 => font(SYSTEM_FONT, size),
        BOLD_TRAIT => font(BOLD_FONT, size),
        ITALIC_TRAIT => font(ITALIC_FONT, size),
        both => font(&system_face_name(SystemFace::REGULAR.with_traits(both)), size),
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
        if name.is_empty() {
            system_font_name(SYSTEM_FONT).to_string()
        } else {
            name
        },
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

/// A size below zero, or none at all, becomes the usual one; zero stays.
fn asked_size(size: f64) -> f64 {
    if size >= 0.0 && size.is_finite() {
        size
    } else {
        DEFAULT_NAMED_FONT_SIZE
    }
}

extern "C" fn font_system(_: Class, _: Sel, size: f64) -> Id {
    font(SYSTEM_FONT, asked_size(size))
}

extern "C" fn font_bold(_: Class, _: Sel, size: f64) -> Id {
    font(BOLD_FONT, asked_size(size))
}

extern "C" fn font_italic(_: Class, _: Sel, size: f64) -> Id {
    font(ITALIC_FONT, asked_size(size))
}

extern "C" fn font_named(_: Class, _: Sel, name: Id, size: f64) -> Id {
    if name == 0 {
        return 0;
    }
    font_exact(&string::get(name), asked_size(size), "")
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
    let mut names: Vec<Id> = families().into_iter().map(string::hand_out).collect();
    names.extend(own_fonts().iter().map(|(family, _)| string::hand_out(family)));
    collections::array_from(&names)
}

/// The fonts the game brought along: the family and the name of each.
fn own_fonts() -> Vec<(String, String)> {
    let all = all_available_fonts().into_iter();
    all.map(|(name, _)| {
        let family = match family_of(&name) {
            Some(family) => family.to_string(),
            None => name.split('-').next().unwrap_or_default().to_string(),
        };
        (family, name)
    })
    .collect()
}

extern "C" fn font_names_for_family(_: Class, _: Sel, family: Id) -> Id {
    if family == 0 {
        return collections::array_from(&[]);
    }
    let family = string::get(family);
    let mut names: Vec<String> = names_in(&family).into_iter().map(str::to_string).collect();
    let own = own_fonts().into_iter().filter(|(of, _)| *of == family);
    for (_, name) in own {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let names: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    collections::array_from(&names)
}

extern "C" fn font_with_size(this: Id, _: Sel, size: f64) -> Id {
    // A size that is none leaves the font as it is.
    let size = if size > 0.0 && size.is_finite() {
        size
    } else {
        font_size(this)
    };
    font_exact(
        &text_of(get_id(this, "fontName")),
        size,
        &text_of(get_id(this, "textStyle")),
    )
}

extern "C" fn font_descriptor(this: Id, _: Sel) -> Id {
    let (name, size) = font_name_and_size(this);
    let style = text_of(get_id(this, "textStyle"));
    super::font_descriptor::descriptor_for_font(&name, size, &style)
}

extern "C" fn font_point_size(this: Id, _: Sel) -> f64 {
    font_size(this)
}

extern "C" fn font_name(this: Id, _: Sel) -> Id {
    let own = get_id(this, "fontName");
    let name = text_of(own);
    match plain_name(&name) {
        plain if plain.len() < name.len() => string::hand_out(plain),
        _ => own,
    }
}

extern "C" fn font_family(this: Id, _: Sel) -> Id {
    let name = text_of(get_id(this, "fontName"));
    string::make(family_name_of(&name))
}

/// The family `UIKit` tells of the font of this name.
pub(super) fn family_name_of(name: &str) -> &str {
    let name = plain_name(name);
    if name.starts_with(".HelveticaNeueInterface") {
        ".Helvetica Neue Interface"
    } else if name.starts_with('.') {
        ".AppleSystemUIFont"
    } else {
        family_of(name).unwrap_or_else(|| name.split('-').next().unwrap_or(""))
    }
}

fn measures(this: Id) -> (Measures, f64) {
    let (name, size) = font_name_and_size(this);
    (font_measures(&name), size)
}

extern "C" fn font_line_height(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    (own.ascender + own.descender) * size
}

/// The extra gap between lines, which is not part of `lineHeight`.
extern "C" fn font_leading(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    own.leading * size
}

pub(super) extern "C" fn font_ascender(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    own.ascender * size
}

extern "C" fn font_descender(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    -own.descender * size
}

extern "C" fn font_cap_height(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    own.capital * size
}

extern "C" fn font_x_height(this: Id, _: Sel) -> f64 {
    let (own, size) = measures(this);
    own.small * size
}

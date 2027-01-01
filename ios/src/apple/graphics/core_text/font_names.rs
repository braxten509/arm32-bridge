//! The names a font tells, and the setting that makes its digits all equally wide.
//!
//! Used by `super::{font, font_tables, descriptor}` and `screens::controls::font_descriptor`. Uses
//! `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::drawing` and `super::constants`.
//!
//! Where another font stands in for one of Apple's, the names are those of Apple's font: they follow from its
//! PostScript name and its family. A game's own font tells what its file says.
//!
//! Main parts, in order: `Names`, `names_of` a font, `even_digit_settings` and `wants_even_digits`.

use super::constants::{KEY_FEATURE_SELECTOR_ID, KEY_FEATURE_TYPE_ID, KEY_FONT_FEATURE_SETTINGS};
use super::{dictionary_entry, dictionary_f64, dictionary_string};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{family_of, is_stand_in, plain_name, LoadedFace};
use crate::apple_objects::runtime::Id;

/// `kNumberSpacingType` and `kMonospacedNumbersSelector`.
const DIGIT_SPACING: f64 = 6.0;
const EVEN_SPACING: f64 = 0.0;
/// The same setting by the name OpenType has for it.
const OPEN_TYPE_TAG: &str = "CTFeatureOpenTypeTag";
const OPEN_TYPE_VALUE: &str = "CTFeatureOpenTypeValue";
const EVEN_DIGITS_TAG: &str = "tnum";

const SYSTEM_FAMILY: &str = ".AppleSystemUIFont";
const OLD_SYSTEM_FAMILY: &str = ".Helvetica Neue Interface";
const SYSTEM_NAMES: &str = ".SFUI";
const PLAIN_STYLE: &str = "Regular";

/// What a font is called.
pub(super) struct Names {
    pub(super) postscript: String,
    pub(super) family: String,
    pub(super) full: String,
    pub(super) style: String,
}

/// The style word derived from a known Apple PostScript face name (`"HelveticaNeue-Bold"` -> `"Bold"`).
pub(super) fn style_of_name(name: &str) -> String {
    plain_name(name)
        .rsplit_once('-')
        .map(|(_, style)| spaced(style.trim_end_matches("MT")))
        .unwrap_or_else(|| PLAIN_STYLE.to_string())
}

/// The names of the font `name`, whose letters come from `loaded`; None for a game's own font.
pub(super) fn names_of(name: &str, loaded: Option<LoadedFace>) -> Option<Names> {
    let name = plain_name(name);
    if !is_stand_in(name, loaded) {
        return None;
    }
    let style = name
        .rsplit_once('-')
        .map(|(_, style)| spaced(style.trim_end_matches("MT")));
    let family = match name {
        name if name.starts_with(SYSTEM_NAMES) => SYSTEM_FAMILY.to_string(),
        name if name.starts_with(".Helvetica") => OLD_SYSTEM_FAMILY.to_string(),
        name if name.starts_with('.') => name.split('-').next().unwrap_or(name).to_string(),
        name => family_of(name).unwrap_or(name).to_string(),
    };
    let shown = if name.starts_with(SYSTEM_NAMES) {
        "System Font"
    } else {
        &family
    };
    let full = match &style {
        Some(_) if name.starts_with('.') && !name.starts_with(SYSTEM_NAMES) => name.to_string(),
        Some(style) => format!("{shown} {style}"),
        None => shown.to_string(),
    };
    Some(Names {
        postscript: name.to_string(),
        full,
        family,
        style: style.unwrap_or_else(|| PLAIN_STYLE.to_string()),
    })
}

/// `DemiBold` in words.
fn spaced(style: &str) -> String {
    let mut words = String::new();
    for letter in style.chars() {
        if letter.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.push(letter);
    }
    words
}

/// The list of settings for digits that are all as wide as each other.
pub(crate) fn even_digit_settings() -> Id {
    let setting = collections::dictionary_from(&[
        (
            string::make(KEY_FEATURE_TYPE_ID),
            collections::number_int(DIGIT_SPACING as i64),
        ),
        (
            string::make(KEY_FEATURE_SELECTOR_ID),
            collections::number_int(EVEN_SPACING as i64),
        ),
    ]);
    collections::array_from(&[setting])
}

/// Whether the settings in a descriptor's attributes ask for even digits; None if they don't speak of digits.
pub(crate) fn wants_even_digits(attributes: Id) -> Option<bool> {
    let settings = dictionary_entry(attributes, KEY_FONT_FEATURE_SETTINGS);
    if settings == 0 || !collections::is_array(settings) {
        return None;
    }
    let asked = |setting: &Id| {
        if dictionary_string(*setting, OPEN_TYPE_TAG).is_some_and(|tag| tag == EVEN_DIGITS_TAG) {
            return Some(dictionary_f64(*setting, OPEN_TYPE_VALUE) != Some(0.0));
        }
        let speaks_of_digits = dictionary_f64(*setting, KEY_FEATURE_TYPE_ID) == Some(DIGIT_SPACING);
        speaks_of_digits.then(|| dictionary_f64(*setting, KEY_FEATURE_SELECTOR_ID) == Some(EVEN_SPACING))
    };
    collections::array_items(settings).iter().rev().find_map(asked)
}

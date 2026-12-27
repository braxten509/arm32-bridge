//! Which face a Core Text font or descriptor turns into when other traits or another weight are asked for.
//!
//! Used by `super::font`. Uses `super::{constants, descriptor, font}`, `core_data::{collections, string}`,
//! `graphics::drawing`, `screens::controls` and `loader::symbols`.
//!
//! The faces and traits are `UIFont`'s own rules, so that both answer alike.
//!
//! Main parts, in order: `register`, the traits of a font, its traits dictionary, the face with other traits or
//! another weight, and `CTFontDescriptorCreateCopyWithSymbolicTraits`.

use super::constants::{
    KEY_FONT_DISPLAY_NAME, KEY_FONT_FAMILY_NAME, KEY_FONT_NAME, KEY_FONT_SLANT_TRAIT, KEY_FONT_STYLE_NAME,
    KEY_FONT_SYMBOLIC_TRAIT, KEY_FONT_TRAITS, KEY_FONT_WEIGHT_TRAIT, KEY_FONT_WIDTH_TRAIT,
};
use super::descriptor::{descriptor_attributes, make_descriptor_from_pairs};
use super::{dictionary_entry, dictionary_string};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    apple_face, face_changed, family_of, has_even_digits, line_share, loaded_face_named, own_face_with_traits,
    plain_name, symbolic_traits, weight_of, with_even_digits, with_line_share, LoadedFace, SystemFace, Width,
    BOLD_TRAIT, CLASS_TRAITS, CONDENSED_TRAIT, EXPANDED_TRAIT, ITALIC_TRAIT, MONOSPACE_TRAIT,
};
use crate::apple::screens::controls;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// The traits by which the faces of the system's fonts differ.
const FACE_TRAITS: u32 = BOLD_TRAIT | ITALIC_TRAIT | CONDENSED_TRAIT | EXPANDED_TRAIT | MONOSPACE_TRAIT;
/// The lightest `kCTFontWeightTrait` (semibold) drawn with a bold face.
const BOLD_FACE_WEIGHT: f64 = 0.3;
/// `UIFontWeight`'s value for each hundred of a font's thickness, from 100 to 900.
const WEIGHT_VALUES: [f64; 9] = [-0.8, -0.6, -0.4, 0.0, 0.23, 0.3, 0.4, 0.56, 0.62];
/// The thicknesses of the values above, as `SystemFace` names them.
const WEIGHT_NAMES: [&str; 9] = [
    "Ultralight",
    "Thin",
    "Light",
    "Regular",
    "Medium",
    "Semibold",
    "Bold",
    "Heavy",
    "Black",
];
const BOLD_WEIGHT: f64 = 0.4;
/// Fonts that weigh other than their names and traits say.
const ODD_WEIGHTS: [(&str, f64); 1] = [("Impact", 0.62)];
const WIDTH: f64 = 0.2;
const COMPRESSED: f64 = 0.3;
const HALF_TURN: f64 = 180.0;
/// Slants as the iPhone told them: the system's letters, Avenir's eight degrees and the twelve of most others.
const SYSTEM_SLANT: f64 = 0.069;
const AVENIR_SLANT: f64 = 8.0 / HALF_TURN;
const USUAL_SLANT: f64 = 12.0 / HALF_TURN;

pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CTFontDescriptorCreateCopyWithSymbolicTraits",
        descriptor_create_copy_with_symbolic_traits as usize,
    );
}

/// The symbolic traits of a font of this name whose letters come from `loaded`.
pub(super) fn traits_of_face(name: &str, loaded: Option<LoadedFace>) -> u32 {
    let mut traits = symbolic_traits(name);
    if is_own_font(name) {
        // A font made from a file's bytes has no name to look its face up by.
        if let Some(loaded) = loaded {
            if loaded.face.is_bold() {
                traits |= BOLD_TRAIT;
            }
            if loaded.face.is_italic() || loaded.face.is_oblique() {
                traits |= ITALIC_TRAIT;
            }
            if loaded.face.is_monospaced() {
                traits |= MONOSPACE_TRAIT;
            }
        }
    }
    traits
}

/// Whether a font of this name is neither the system's nor one of Apple's.
pub(super) fn is_own_font(name: &str) -> bool {
    SystemFace::of_name(name).is_none() && apple_face(plain_name(name)).is_none()
}

/// The dictionary `kCTFontTraitsAttribute` answers with, for a font whose letters come from `loaded`. The caller
/// owns it.
pub(super) fn traits_dictionary(name: &str, traits: u32, loaded: Option<LoadedFace>) -> Id {
    let number = |value: f64| counted::autorelease(collections::number_float(value));
    let symbolic = counted::autorelease(collections::number_int(i64::from(traits)));
    collections::dictionary_from(&[
        (string::hand_out(KEY_FONT_SYMBOLIC_TRAIT), symbolic),
        (
            string::hand_out(KEY_FONT_WEIGHT_TRAIT),
            number(weight_value(name, traits)),
        ),
        (
            string::hand_out(KEY_FONT_WIDTH_TRAIT),
            number(width_value(name, traits)),
        ),
        (
            string::hand_out(KEY_FONT_SLANT_TRAIT),
            number(slant_value(name, traits, loaded)),
        ),
    ])
}

/// `kCTFontWeightTrait`: by the system face's thickness, else by the words of the name and whether the font is bold.
fn weight_value(name: &str, traits: u32) -> f64 {
    let plain = plain_name(name);
    if let Some(face) = SystemFace::of_name(plain) {
        return WEIGHT_VALUES[face.weight as usize];
    }
    if let Some(&(_, weight)) = ODD_WEIGHTS.iter().find(|(own, _)| *own == plain) {
        return weight;
    }
    let hundred = usize::from(weight_of(plain) / 100);
    let weight = WEIGHT_VALUES[hundred.clamp(1, WEIGHT_VALUES.len()) - 1];
    let lower = plain.to_ascii_lowercase();
    let is_half_bold = lower.contains("semi") || lower.contains("demi");
    if traits & BOLD_TRAIT != 0 {
        // A bold face by its file or by Apple's word, whose name may say less.
        if is_half_bold {
            weight.max(BOLD_FACE_WEIGHT)
        } else {
            weight.max(BOLD_WEIGHT)
        }
    } else if weight >= BOLD_FACE_WEIGHT && apple_face(plain).is_some() {
        // A face that Apple does not call bold weighs as a plain one, whatever its name says.
        0.0
    } else {
        weight
    }
}

/// `kCTFontWidthTrait`, in `UIFontWidth`'s values.
fn width_value(name: &str, traits: u32) -> f64 {
    let is_compressed = SystemFace::of_name(plain_name(name)).is_some_and(|face| face.width == Width::Compressed);
    match () {
        () if is_compressed => -COMPRESSED,
        () if traits & CONDENSED_TRAIT != 0 => -WIDTH,
        () if traits & EXPANDED_TRAIT != 0 => WIDTH,
        () => 0.0,
    }
}

/// `kCTFontSlantTrait`: the angle the letters lean at, as a share of a half turn.
fn slant_value(name: &str, traits: u32, loaded: Option<LoadedFace>) -> f64 {
    if traits & ITALIC_TRAIT == 0 {
        return 0.0;
    }
    let plain = plain_name(name);
    if SystemFace::of_name(plain).is_some() {
        return SYSTEM_SLANT;
    }
    if let Some(apple) = apple_face(plain) {
        let is_avenir = family_of(apple) == Some("Avenir");
        return if is_avenir { AVENIR_SLANT } else { USUAL_SLANT };
    }
    let angle = loaded.map_or(0.0, |loaded| f64::from(loaded.face.italic_angle()));
    if angle == 0.0 {
        USUAL_SLANT
    } else {
        -angle / HALF_TURN
    }
}

/// The face of the family of `name`, a font with the traits `own`, whose traits in `mask` are those of `value`: its
/// name, and its letters where the app's files choose them; None where the family has none. What the name says
/// beside the face (digits, lines) stays.
pub(super) fn face_with_symbolic_traits(
    name: &str,
    own: u32,
    value: u32,
    mask: u32,
) -> Option<(String, Option<LoadedFace>)> {
    let plain = plain_name(name);
    let wanted = own & !mask | value & mask;
    let mut letters = None;
    let face = if let Some(system) = SystemFace::of_name(plain) {
        if (system.symbolic_traits() ^ wanted) & FACE_TRAITS == 0 {
            plain.to_string()
        } else {
            controls::system_face_name(system.with_traits(wanted))
        }
    } else if let Some(apple) = apple_face(plain) {
        face_changed(apple, value, mask)?.to_string()
    } else if own & mask & !CLASS_TRAITS == value & mask & !CLASS_TRAITS {
        plain.to_string()
    } else {
        let (face, loaded) = own_face_with_traits(plain, wanted)?;
        letters = Some(loaded);
        face
    };
    Some((with_what_it_says(name, &face), letters))
}

/// The name of the face of the family of `name` with the weight `kCTFontWeightTrait` asks for.
pub(super) fn face_of_weight(name: String, weight: f64) -> String {
    if let Some(face) = SystemFace::of_name(&name) {
        let distance = |listed: f64| (listed - weight).abs();
        let nearest = (0..WEIGHT_VALUES.len())
            .min_by(|&left, &right| distance(WEIGHT_VALUES[left]).total_cmp(&distance(WEIGHT_VALUES[right])));
        let wanted = nearest.and_then(|place| SystemFace::of_name(&format!(".SFUI-{}", WEIGHT_NAMES[place])));
        let Some(wanted) = wanted else {
            return name;
        };
        let face = SystemFace {
            weight: wanted.weight,
            demi: false,
            ..face
        };
        return with_what_it_says(&name, &controls::system_face_name(face));
    }
    let own = symbolic_traits(&name);
    if weight < BOLD_FACE_WEIGHT || own & BOLD_TRAIT != 0 {
        return name;
    }
    face_with_symbolic_traits(&name, own, BOLD_TRAIT, BOLD_TRAIT).map_or(name, |(face, _)| face)
}

/// `face` with what `name` says beside its face.
fn with_what_it_says(name: &str, face: &str) -> String {
    let named = with_even_digits(face, has_even_digits(name));
    match line_share(name) {
        Some(share) => with_line_share(&named, share),
        None => named,
    }
}

extern "C" fn descriptor_create_copy_with_symbolic_traits(original: Id, value: u32, mask: u32) -> Id {
    let Some(attributes) = descriptor_attributes(original) else {
        return 0;
    };
    let own = controls::traits_of_attributes(attributes);
    // Nothing to change: the copy keeps all that the descriptor says.
    if own & mask == value & mask {
        return make_descriptor_from_pairs(&collections::dictionary_pairs(attributes));
    }
    match pairs_with_traits(attributes, own, value, mask) {
        Some(pairs) => make_descriptor_from_pairs(&pairs),
        None => 0,
    }
}

/// The attributes of the descriptor like the one of `attributes`, with the traits `own`, after the wish for others;
/// None where the family has no such face.
fn pairs_with_traits(attributes: Id, own: u32, value: u32, mask: u32) -> Option<Vec<(Id, Id)>> {
    let wanted = own & !mask | value & mask;
    let start =
        dictionary_string(attributes, KEY_FONT_NAME).or_else(|| dictionary_string(attributes, KEY_FONT_FAMILY_NAME));
    let (mut pairs, face, traits) = match start.filter(|start| SystemFace::of_name(start).is_none()) {
        // The system's fonts have usage names and text styles, which `UIFont`'s descriptors know.
        None => {
            let pairs = controls::attributes_with_traits(attributes, wanted)?;
            let dictionary = collections::dictionary_from(&pairs);
            let face = dictionary_string(dictionary, KEY_FONT_NAME).unwrap_or_default();
            let traits = controls::traits_of_attributes(dictionary);
            counted::release(dictionary);
            (pairs, face, traits)
        }
        Some(start) => {
            let (face, _) = face_with_symbolic_traits(&start, own, value, mask)?;
            let face = plain_name(&face).to_string();
            // An app's own font tells the traits asked for.
            let traits = if apple_face(&face).is_some() {
                symbolic_traits(&face)
            } else {
                wanted
            };
            let mut pairs = collections::dictionary_pairs(attributes);
            pairs.retain(|(key, _)| !is_one_of(*key, &[KEY_FONT_NAME]));
            pairs.push((string::hand_out(KEY_FONT_NAME), string::hand_out(&face)));
            (pairs, face, traits)
        }
    };
    // What told of the old face goes, and the entries that follow from the face are those of the new one.
    pairs.retain(|(key, _)| !is_one_of(*key, &[KEY_FONT_STYLE_NAME, KEY_FONT_DISPLAY_NAME, KEY_FONT_TRAITS]));
    let entry = counted::autorelease(traits_of_copy(attributes, &face, traits));
    pairs.push((string::hand_out(KEY_FONT_TRAITS), entry));
    Some(pairs)
}

/// The traits dictionary of `attributes` with the symbolic traits `traits`, and with the numeric ones it has told
/// of `face`. The caller owns it.
fn traits_of_copy(attributes: Id, face: &str, traits: u32) -> Id {
    let fresh = traits_dictionary(face, traits, loaded_face_named(face));
    let mut entries = collections::dictionary_pairs(dictionary_entry(attributes, KEY_FONT_TRAITS));
    let had: Vec<String> = entries
        .iter()
        .filter(|(key, _)| string::is_string(*key))
        .map(|(key, _)| string::get(*key))
        .collect();
    for (key, value) in collections::dictionary_pairs(fresh) {
        let name = string::get(key);
        if name != KEY_FONT_SYMBOLIC_TRAIT && !had.contains(&name) {
            continue;
        }
        entries.retain(|(own, _)| !is_one_of(*own, &[&name]));
        entries.push((key, value));
    }
    let made = collections::dictionary_from(&entries);
    counted::release(fresh);
    made
}

fn is_one_of(key: Id, names: &[&str]) -> bool {
    string::is_string(key) && names.contains(&string::get(key).as_str())
}

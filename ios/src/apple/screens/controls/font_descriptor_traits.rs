//! What a descriptor's attributes come to when symbolic traits or a design are asked for, and the font they name.
//!
//! Used by `super::font_descriptor` and `graphics::core_text`. Uses `super::{font_descriptor_matching, fonts,
//! text_styles}`, `core_data::{collections, string}`, `graphics::drawing` and `apple_objects::runtime`.
//!
//! Main parts, in order: `font_of_attributes`, `attributes_with_traits`, `attributes_with_design`, and the traits
//! the attributes stand for.

use super::font_descriptor::{
    ATTRIBUTE_FACE, ATTRIBUTE_FAMILY, ATTRIBUTE_NAME, ATTRIBUTE_SIZE, ATTRIBUTE_TEXT_STYLE, ATTRIBUTE_TRAITS,
    TRAIT_SYMBOLIC,
};
use super::font_descriptor_matching::{
    attribute_float, attribute_string, dictionary_pairs_safe, lookup_attribute, remove_attribute_key,
    symbolic_traits_from_attributes, upsert_pair,
};
use super::fonts::{font, font_with_style, system_face_name};
use super::text_styles::StyleForm;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    apple_face, face_with_traits, own_face_with_traits, symbolic_traits, Design, SystemFace, BOLD_TRAIT,
    CONDENSED_TRAIT, EXPANDED_TRAIT, ITALIC_TRAIT, MONOSPACE_TRAIT,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The usage name a font keeps, since its name alone does not tell it.
const DEMI_USAGE: &str = "CTFontDemiUsage";
/// The traits by which the faces of the system's fonts differ.
const FACE_TRAITS: u32 = BOLD_TRAIT | ITALIC_TRAIT | CONDENSED_TRAIT | EXPANDED_TRAIT | MONOSPACE_TRAIT;

/// The designs by the names `UIFontDescriptorSystemDesign` gives them.
const DESIGNS: [(&str, Design); 4] = [
    ("NSCTFontUIFontDesignDefault", Design::Standard),
    ("NSCTFontUIFontDesignSerif", Design::Serif),
    ("NSCTFontUIFontDesignRounded", Design::Rounded),
    ("NSCTFontUIFontDesignMonospaced", Design::Monospaced),
];

/// The font the name, family, usage and traits among `attributes` ask for.
pub(super) fn font_of_attributes(attributes: Id, size: f64) -> Id {
    let traits = given_traits(attributes);
    let style = attribute_string(attributes, ATTRIBUTE_TEXT_STYLE).unwrap_or_default();
    let form = StyleForm::of_name(&style);
    if let Some(name) = filled(attributes, ATTRIBUTE_NAME) {
        let Some(named) = SystemFace::of_name(&name) else {
            return font_with_style(&name, size, &style);
        };
        // The bold and italic of traits that the name does not have pick another face of the system's font. A
        // condensed text style may tell of a slant that it does not have.
        let compared = match form {
            Some(form) if form.is_condensed() => BOLD_TRAIT,
            Some(_) => BOLD_TRAIT | ITALIC_TRAIT,
            None => FACE_TRAITS,
        };
        let differs = traits.filter(|traits| (named.symbolic_traits() ^ traits) & compared != 0);
        let face = match (differs, form) {
            (Some(traits), Some(form)) => {
                let condensed = if form.is_condensed() { CONDENSED_TRAIT } else { 0 };
                in_design(form.with_traits(traits | condensed).face(), named.design)
            }
            (Some(traits), None) => with_usage(named, &style).with_traits(traits),
            (None, _) => with_usage(named, &style),
        };
        let kept = match form {
            Some(_) => style.as_str(),
            None if face.demi => DEMI_USAGE,
            None => "",
        };
        return if differs.is_some() {
            font_with_style(&system_face_name(face), size, kept)
        } else {
            font_with_style(&name, size, kept)
        };
    }
    if let Some(family) = filled(attributes, ATTRIBUTE_FAMILY) {
        return font(&face_of_family(family, attributes, traits), size);
    }
    let face = SystemFace::of_usage_name(&style).unwrap_or(SystemFace::REGULAR);
    let face = traits.map_or(face, |traits| face.with_traits(traits));
    font_with_style(&system_face_name(face), size, if face.demi { DEMI_USAGE } else { "" })
}

/// The name of the font of a family that a face's name or the traits ask for.
fn face_of_family(family: String, attributes: Id, traits: Option<u32>) -> String {
    if let Some(face) = filled(attributes, ATTRIBUTE_FACE) {
        return format!("{family}-{face}");
    }
    if let Some(plain) = apple_face(&family) {
        let wanted = traits.and_then(|traits| face_with_traits(plain, traits));
        return wanted.unwrap_or(plain).to_string();
    }
    let traits = traits.unwrap_or(0);
    match (traits & BOLD_TRAIT != 0, traits & ITALIC_TRAIT != 0) {
        (true, true) => format!("{family}-BoldItalic"),
        (true, false) => format!("{family}-Bold"),
        (false, true) => format!("{family}-Italic"),
        (false, false) => family,
    }
}

/// The attributes of the descriptor like the one of `current` with the symbolic traits `traits`; None where the
/// font's family has no such face.
pub(crate) fn attributes_with_traits(current: Id, traits: u32) -> Option<Vec<(Id, Id)>> {
    let name = filled(current, ATTRIBUTE_NAME);
    let family = filled(current, ATTRIBUTE_FAMILY);
    let style = attribute_string(current, ATTRIBUTE_TEXT_STYLE).unwrap_or_default();
    let system = name.as_deref().and_then(SystemFace::of_name);
    let mut pairs = dictionary_pairs_safe(current);
    let is_system = system.is_some() || name.is_none() && family.is_none();
    let found = match StyleForm::of_name(&style).filter(|_| name.is_none() || system.is_some()) {
        // Evenly wide letters are no form of a text style.
        Some(form) if traits & MONOSPACE_TRAIT == 0 => {
            let made = form.with_traits(traits);
            let face = in_design(made.face(), system.map_or(Design::Standard, |face| face.design));
            set_text(&mut pairs, ATTRIBUTE_NAME, &system_face_name(face));
            set_text(&mut pairs, ATTRIBUTE_TEXT_STYLE, &made.name());
            resize(&mut pairs, current, form, made);
            made.traits_with_face(face)
        }
        form if form.is_some() || is_system => {
            let usual = SystemFace::of_usage_name(&style);
            let start = system.or(usual).unwrap_or(SystemFace::REGULAR);
            let face = with_usage(start, &style).with_traits(traits);
            set_text(&mut pairs, ATTRIBUTE_NAME, &system_face_name(face));
            set_usage(&mut pairs, face);
            face.symbolic_traits()
        }
        _ => {
            let start = name.or(family)?;
            if let Some(start) = apple_face(&start) {
                let face = face_with_traits(start, traits)?;
                set_text(&mut pairs, ATTRIBUTE_NAME, face);
                remove_attribute_key(&mut pairs, ATTRIBUTE_FACE);
                symbolic_traits(face)
            } else {
                // The app's own font: its name wins over the traits when the font is made, so name the face.
                let same = BOLD_TRAIT | ITALIC_TRAIT;
                if (symbolic_traits(&start) ^ traits) & same != 0 {
                    if let Some((face, _)) = own_face_with_traits(&start, traits) {
                        set_text(&mut pairs, ATTRIBUTE_NAME, &face);
                    }
                }
                traits
            }
        }
    };
    set_traits(&mut pairs, current, found);
    Some(pairs)
}

/// The attributes of the descriptor like the one of `current` in another design; None for other fonts than the
/// system's and for designs there are not.
pub(super) fn attributes_with_design(current: Id, design: Id) -> Option<Vec<(Id, Id)>> {
    if design == 0 || !string::is_string(design) {
        return None;
    }
    let design = string::get(design);
    let (_, design) = DESIGNS.iter().find(|(name, _)| *name == design)?;
    let style = attribute_string(current, ATTRIBUTE_TEXT_STYLE).unwrap_or_default();
    let start = match filled(current, ATTRIBUTE_NAME) {
        Some(name) => SystemFace::of_name(&name)?,
        None if filled(current, ATTRIBUTE_FAMILY).is_some() => return None,
        None => SystemFace::of_usage_name(&style).unwrap_or(SystemFace::REGULAR),
    };
    let start = with_usage(start, &style);
    let form = StyleForm::of_name(&style);
    // The rounded letters of a text style's font are not the composite ones of the other system fonts.
    let design = match (*design, form) {
        (Design::Rounded, Some(_)) => Design::TextRounded,
        (design, _) => design,
    };
    let face = start.designed(design);
    let mut pairs = dictionary_pairs_safe(current);
    set_text(&mut pairs, ATTRIBUTE_NAME, &system_face_name(face));
    let traits = match form {
        Some(form) => form.traits_with_face(face),
        None => {
            set_usage(&mut pairs, face);
            face.symbolic_traits()
        }
    };
    set_traits(&mut pairs, current, traits);
    Some(pairs)
}

/// A text style's face in the design of the font it is made from.
fn in_design(face: SystemFace, design: Design) -> SystemFace {
    match design {
        Design::Standard => face,
        design => face.designed(design),
    }
}

/// A form with sizes of its own, or one left for another, keeps the font's place among the text sizes. A size that
/// is none of the style's stays.
fn resize(pairs: &mut Vec<(Id, Id)>, current: Id, old: StyleForm, new: StyleForm) {
    let Some(size) = attribute_float(current, ATTRIBUTE_SIZE) else {
        return;
    };
    if let Some(place) = old.place_of_size(size).filter(|&place| new.size(place) != size) {
        let value = counted::autorelease(collections::number_float(new.size(place)));
        upsert_pair(pairs, string::hand_out(ATTRIBUTE_SIZE), value);
    }
}

/// The symbolic traits of the font that `attributes` without traits of their own name.
pub(crate) fn traits_of_attributes(attributes: Id) -> u32 {
    if let Some(traits) = given_traits(attributes) {
        return traits;
    }
    if let Some(name) = filled(attributes, ATTRIBUTE_NAME) {
        return symbolic_traits(&name);
    }
    let family = filled(attributes, ATTRIBUTE_FAMILY);
    family.and_then(|family| apple_face(&family)).map_or(0, symbolic_traits)
}

/// The symbolic traits written among the attributes, if any are.
fn given_traits(attributes: Id) -> Option<u32> {
    let traits = lookup_attribute(attributes, ATTRIBUTE_TRAITS);
    let written = traits != 0 && lookup_attribute(traits, TRAIT_SYMBOLIC) != 0;
    written.then(|| symbolic_traits_from_attributes(attributes))
}

fn filled(attributes: Id, key: &str) -> Option<String> {
    attribute_string(attributes, key).filter(|text| !text.is_empty())
}

fn with_usage(face: SystemFace, usage: &str) -> SystemFace {
    let asked = SystemFace::of_usage_name(usage);
    SystemFace {
        demi: asked.is_some_and(|asked| asked.demi) && asked.is_some_and(|asked| asked.weight == face.weight),
        ..face
    }
}

fn set_text(pairs: &mut Vec<(Id, Id)>, key: &str, text: &str) {
    upsert_pair(pairs, string::hand_out(key), string::hand_out(text));
}

fn set_usage(pairs: &mut Vec<(Id, Id)>, face: SystemFace) {
    match face.usage_name() {
        Some(usage) => set_text(pairs, ATTRIBUTE_TEXT_STYLE, &usage),
        None => remove_attribute_key(pairs, ATTRIBUTE_TEXT_STYLE),
    }
}

/// Writes `traits` into the traits dictionary, keeping what else it says.
fn set_traits(pairs: &mut Vec<(Id, Id)>, current: Id, traits: u32) {
    let mut written = dictionary_pairs_safe(lookup_attribute(current, ATTRIBUTE_TRAITS));
    upsert_pair(
        &mut written,
        string::hand_out(TRAIT_SYMBOLIC),
        counted::autorelease(collections::number_int(i64::from(traits))),
    );
    upsert_pair(
        pairs,
        string::hand_out(ATTRIBUTE_TRAITS),
        counted::autorelease(collections::dictionary_from(&written)),
    );
}

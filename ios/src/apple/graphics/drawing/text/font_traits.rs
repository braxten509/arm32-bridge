//! The symbolic traits of any font by its name, and the face of its family that has the traits asked for.
//!
//! Used by `super::fonts`, `screens::controls::{fonts, font_descriptor}` and `core_text`. Uses
//! `super::{apple_fonts, fonts, system_faces}`. `super::fonts` keeps a name's traits with its face, so that asking
//! for them again costs no search.
//!
//! What an iPhone answers for its own fonts follows from the words in their names, from the family's kind of letters
//! and from a few facts that no name tells; all were measured with Apple's public methods. A font the app brought
//! along tells its traits itself, or by its name.
//!
//! Main parts, in order: the facts, `symbolic_traits`, the faces of Apple's families (`face_with_traits` for
//! `UIFont`, `face_changed` for Core Text) and of the app's own (`own_face_with_traits`).

use super::apple_fonts::{face_named, family_of, names_in};
use super::fonts::{games_fonts, games_own, is_games_own, known_traits, LoadedFace};
use super::system_faces::{
    SystemFace, BOLD_TRAIT, CLASS_TRAITS, COLOR_GLYPHS_TRAIT, CONDENSED_TRAIT, EXPANDED_TRAIT, ITALIC_TRAIT,
    MONOSPACE_TRAIT,
};

const CLASS_SHIFT: u32 = 28;
/// The kind of letters of every family that the list below does not name: without serifs.
const SANS_CLASS: u32 = 8;
/// The other kinds of letters, by their number in the top four traits, and their families.
const CLASSES: &[(u32, &[&str])] = &[
    (
        0,
        &[
            "Al Nile",
            "Apple Symbols",
            "Arial Hebrew",
            "Damascus",
            "Farah",
            "Geeza Pro",
            "Kailasa",
            "Kefa",
            "Malayalam Sangam MN",
            "Mishafi",
            "Noto Nastaliq Urdu",
            "Sinhala Sangam MN",
        ],
    ),
    (
        1,
        &[
            "Academy Engraved LET",
            "Cochin",
            "Hiragino Mincho ProN",
            "Hoefler Text",
            "Palatino",
            "Party LET",
            "STIX Two Math",
            "STIX Two Text",
            "Savoye LET",
            "Times New Roman",
        ],
    ),
    (2, &["Baskerville", "Charter"]),
    (3, &["Bodoni 72", "Bodoni 72 Oldstyle", "Bodoni 72 Smallcaps", "Didot"]),
    (4, &["American Typewriter", "Georgia"]),
    (5, &["Copperplate", "Courier", "Courier New", "Rockwell"]),
    (
        10,
        &[
            "Bradley Hand",
            "Chalkboard SE",
            "Marker Felt",
            "Noteworthy",
            "Snell Roundhand",
            "Zapfino",
        ],
    ),
    (
        12,
        &["Apple Color Emoji", "Bodoni Ornaments", "Symbol", "Zapf Dingbats"],
    ),
];
/// The fonts whose traits are not what their names and families say.
const ODD_TRAITS: [(&str, u32); 5] = [
    ("ArialRoundedMTBold", 0x8000_0000),
    ("BradleyHandITCTT-Bold", 0xA000_0022),
    ("Impact", 0x8000_0042),
    ("MarkerFelt-Wide", 0xA000_0002),
    ("Thonburi-Light", 0),
];
const BOLD_WORDS: [&str; 7] = ["bold", "heavy", "black", "-w5", "-w6", "-w7", "-w8"];
const EVEN_WORDS: [&str; 3] = ["courier", "menlo", "mono"];
/// The traits by which the faces of one family are told apart; evenly wide counts only when asked for.
const TELLING: u32 = ITALIC_TRAIT | BOLD_TRAIT | EXPANDED_TRAIT | CONDENSED_TRAIT | COLOR_GLYPHS_TRAIT;

/// The words for a thickness in a name, the one wanted most first, among faces that are not bold and bold ones.
const PLAIN_ORDER: [&str; 12] = [
    "book",
    "",
    "regular",
    "roman",
    "plain",
    "w3",
    "medium",
    "light",
    "thin",
    "extralight",
    "ultralight",
    "w4",
];
const BOLD_ORDER: [&str; 13] = [
    "bold",
    "w6",
    "heavy",
    "semibold",
    "demibold",
    "black",
    "extrabold",
    "extrablack",
    "ultrabold",
    "wide",
    "w5",
    "w7",
    "w8",
];
/// Thickness words that a name may end with without a dash before them; longer ones before those they hold.
const END_WORDS: [&str; 12] = [
    "semibold",
    "demibold",
    "extrabold",
    "ultrabold",
    "ultralight",
    "extralight",
    "medium",
    "bold",
    "light",
    "thin",
    "heavy",
    "black",
];
/// The faces the iPhone answers with when a slant is wanted of a font whose file only bends its thickness.
const PINGFANG_SLANTED: [(&str, &str); 3] = [("-Light", "-Thin"), ("-Thin", "-Ultralight"), ("-Medium", "-Medium")];
const SYRIAC_SLANTED: [(&str, &str); 5] = [
    ("_Black", "_Black"),
    ("_ExtraBold", "_ExtraBold"),
    ("_ExtraLight", "_Thin"),
    ("_Light", "_ExtraLight"),
    ("_Medium", "_Medium"),
];
const SYRIAC: &str = "Noto Sans Syriac";
const PINGFANG: &str = "PingFang";

/// What `symbolicTraits` tells of the font of this name.
pub(crate) fn symbolic_traits(name: &str) -> u32 {
    match SystemFace::of_name(name) {
        Some(face) => face.symbolic_traits(),
        None => known_traits(name),
    }
}

/// The same worked out afresh, for a name whose face, if the app brought it, is `own`.
pub(super) fn traits_by_name(name: &str, own: Option<LoadedFace>) -> u32 {
    if let Some(face) = SystemFace::of_name(name) {
        return face.symbolic_traits();
    }
    match face_named(name).filter(|_| own.is_none()) {
        Some(face) => apple_traits(face),
        None => own_traits(name, own),
    }
}

/// The face of Apple's that this name stands for, unless the app brought a font of that name itself.
pub(crate) fn apple_face(name: &str) -> Option<&'static str> {
    face_named(name).filter(|_| !is_games_own(name))
}

/// The face of the family of `start` with the traits `traits`, as `-fontDescriptorWithSymbolicTraits:` picks it;
/// None where the family has none.
pub(crate) fn face_with_traits(start: &'static str, traits: u32) -> Option<&'static str> {
    let own = apple_traits(start);
    let wanted = traits & !CLASS_TRAITS;
    let asked = wanted & MONOSPACE_TRAIT;
    // A font of no known kind of letters that fits stays as it is.
    let compared = TELLING | asked;
    if own & CLASS_TRAITS == 0 && own & compared == wanted & compared {
        return Some(start);
    }
    let found = best_face(start, wanted, asked, false);
    if found.is_some() || wanted & ITALIC_TRAIT == 0 || wanted & BOLD_TRAIT != 0 && !is_syriac(start) {
        return found;
    }
    // Families whose files cannot slant leave the slant out.
    let upright = || best_face(start, wanted & !ITALIC_TRAIT, asked, false).filter(|&face| face != start);
    match family_of(start)? {
        SYRIAC if wanted & BOLD_TRAIT == 0 => Some(start),
        SYRIAC => upright(),
        family if family.starts_with(PINGFANG) => upright(),
        _ => None,
    }
}

/// The face Core Text copies `start` to when the traits in `mask` are to be those of `value`.
pub(crate) fn face_changed(start: &'static str, value: u32, mask: u32) -> Option<&'static str> {
    let own = apple_traits(start);
    if own & mask == value & mask {
        return Some(start);
    }
    let target = own & !mask | value & mask;
    // Adding only a slant keeps the thickness.
    let is_slanting = mask == ITALIC_TRAIT && value & ITALIC_TRAIT != 0;
    let found = best_face(start, target, mask & !CLASS_TRAITS, is_slanting);
    if found.is_none() && is_slanting {
        return slanted_variable(start);
    }
    found
}

/// The app's own font of the family of `name`, as the files tell families, whose bold and italic are the ones
/// `traits` ask for: its name and its letters.
pub(crate) fn own_face_with_traits(name: &str, traits: u32) -> Option<(String, LoadedFace)> {
    let start = games_own(name)?;
    // The family of up to four faces, and the wider one that holds every thickness and width.
    let small = |face: LoadedFace| record(face, &[1]);
    let large = |face: LoadedFace| record(face, &[16, 1]);
    let family = large(start)?;
    let wanted = traits & (BOLD_TRAIT | ITALIC_TRAIT);
    let usual = if wanted & BOLD_TRAIT != 0 { 700 } else { 400 };
    games_fonts()
        .into_iter()
        .filter(|&(_, face)| large(face).is_some_and(|own| own.eq_ignore_ascii_case(&family)))
        .filter(|(candidate, face)| file_traits(candidate, *face) & (BOLD_TRAIT | ITALIC_TRAIT) == wanted)
        // Of several, the one of the same small family and width, and of the plain thickness.
        .min_by_key(|(candidate, face)| {
            (
                small(*face) != small(start),
                face.face.width().to_number() != start.face.width().to_number(),
                face.face.weight().to_number().abs_diff(usual),
                candidate.len(),
                candidate.clone(),
            )
        })
}

/// The first of the file's records with these numbers.
fn record(loaded: LoadedFace, numbers: &[u16]) -> Option<String> {
    numbers.iter().find_map(|&number| {
        let records = loaded.face.names().into_iter();
        let mut found = records.filter(|record| record.name_id == number);
        found.find_map(|record| record.to_string())
    })
}

/// The traits of an app's font by its name, its file and what the file calls its style.
fn file_traits(name: &str, loaded: LoadedFace) -> u32 {
    let style = record(loaded, &[17, 2]).unwrap_or_default();
    own_traits(name, Some(loaded)) | name_traits(&style.to_ascii_lowercase())
}

fn apple_traits(face: &str) -> u32 {
    if let Some(&(_, traits)) = ODD_TRAITS.iter().find(|(name, _)| *name == face) {
        return traits;
    }
    let family = family_of(face).unwrap_or_default();
    let class = CLASSES
        .iter()
        .find(|(_, families)| families.contains(&family))
        .map_or(SANS_CLASS, |(class, _)| *class);
    let lower = face.to_ascii_lowercase();
    let mut traits = class << CLASS_SHIFT | name_traits(&lower);
    if lower.ends_with("ita") || lower.ends_with("bookit") {
        traits |= ITALIC_TRAIT;
    }
    if lower.contains("emoji") {
        traits |= COLOR_GLYPHS_TRAIT;
    }
    traits
}

/// The traits that the words of a lower case name tell.
fn name_traits(lower: &str) -> u32 {
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let mut traits = 0;
    if has(&["italic", "oblique"]) {
        traits |= ITALIC_TRAIT;
    }
    if has(&BOLD_WORDS) {
        traits |= BOLD_TRAIT;
    }
    if has(&["condensed"]) {
        traits |= CONDENSED_TRAIT;
    }
    if has(&EVEN_WORDS) {
        traits |= MONOSPACE_TRAIT;
    }
    traits
}

/// The traits of a font that is not Apple's: from its file when the app brought it, and from its name.
fn own_traits(name: &str, own: Option<LoadedFace>) -> u32 {
    let mut traits = name_traits(&name.to_ascii_lowercase());
    if name.contains("MediumP4") {
        traits |= BOLD_TRAIT;
    }
    if let Some(loaded) = own {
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
    traits
}

/// The word for the thickness in a face's name, in lower case.
fn weight_word(face: &str) -> String {
    let lower = face.to_ascii_lowercase();
    let style = lower.split_once('-').or_else(|| lower.split_once('_'));
    let Some((_, style)) = style else {
        let end = END_WORDS
            .iter()
            .find(|word| lower.len() > word.len() && lower.ends_with(*word));
        return end.map_or_else(String::new, |word| word.to_string());
    };
    let style = style.split_once('_').map_or(style, |(_, last)| last);
    let mut word = style.replace("bookita", "book").replace("bookit", "book");
    for gone in ["condensed", "italic", "oblique", "mt", "-"] {
        word = word.replace(gone, "");
    }
    word
}

/// The plainest face of `start`'s family that has the traits `wanted`, those in `asked` among them. With
/// `keeps_weight` a face as thick as `start` goes before plainer ones.
fn best_face(start: &str, wanted: u32, asked: u32, keeps_weight: bool) -> Option<&'static str> {
    let compared = TELLING | asked;
    let word = if keeps_weight {
        weight_word(start)
    } else {
        String::new()
    };
    let is_plain_word = matches!(word.as_str(), "" | "roman" | "regular");
    let order: &[&str] = if wanted & BOLD_TRAIT != 0 {
        &BOLD_ORDER
    } else {
        &PLAIN_ORDER
    };
    names_in(family_of(start)?)
        .into_iter()
        .filter(|face| apple_traits(face) & compared == wanted & compared)
        .min_by_key(|face| {
            let own = weight_word(face);
            let differs = !keeps_weight || is_plain_word || own != word;
            let rank = order.iter().position(|listed| *listed == own).unwrap_or(order.len());
            (differs, rank, face.len(), *face)
        })
}

fn is_syriac(face: &str) -> bool {
    family_of(face) == Some(SYRIAC)
}

/// What Core Text answers for a slant of a font whose file only bends its thickness.
fn slanted_variable(start: &'static str) -> Option<&'static str> {
    let family = family_of(start)?;
    let ends: &[(&str, &str)] = match family {
        // The regular one stays itself.
        SYRIAC if !start.contains('_') => return Some(start),
        SYRIAC => &SYRIAC_SLANTED,
        family if family.starts_with(PINGFANG) => &PINGFANG_SLANTED,
        _ => return None,
    };
    let (head, end) = ends
        .iter()
        .find_map(|(end, to)| Some((start.strip_suffix(end)?, *to)))?;
    let wanted = format!("{head}{end}");
    names_in(family).into_iter().find(|face| *face == wanted)
}

//! `NSString`'s lower, upper and capitalized forms, its folding, and its four Unicode forms.
//!
//! Used by `super::register`. Uses `text_rules` for the Unicode tables and `super::compare` for the
//! option bits folding shares with comparing.
//!
//! The locale every method here may be given is not used: only Turkish, Azeri and Lithuanian case
//! rules would differ.
//!
//! Main parts, in order: `register_methods`, the case handlers, folding, and the Unicode forms.

use super::{compare, get, hand_out, hand_out_units, units};
use crate::apple::core_data::text_rules::{self, Form};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Accents are only dropped from Latin, Greek and Cyrillic letters, which end here.
const ACCENTED_SCRIPTS_END: char = '\u{510}';
const WIDTH_FORMS: std::ops::Range<char> = '\u{FF00}'..'\u{FFF0}';

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("lowercaseString", lowercase as usize),
            ("uppercaseString", uppercase as usize),
            ("capitalizedString", capitalized as usize),
            ("localizedLowercaseString", lowercase as usize),
            ("localizedUppercaseString", uppercase as usize),
            ("localizedCapitalizedString", capitalized as usize),
            ("lowercaseStringWithLocale:", lowercase as usize),
            ("uppercaseStringWithLocale:", uppercase as usize),
            ("capitalizedStringWithLocale:", capitalized as usize),
            ("stringByFoldingWithOptions:locale:", folding_with_options as usize),
            ("precomposedStringWithCanonicalMapping", composed as usize),
            ("decomposedStringWithCanonicalMapping", decomposed as usize),
            (
                "precomposedStringWithCompatibilityMapping",
                compatibility_composed as usize,
            ),
            (
                "decomposedStringWithCompatibilityMapping",
                compatibility_decomposed as usize,
            ),
        ],
    );
}

/// Folds a text's width, case and accents as asked, giving the text a search would compare.
pub(crate) fn folded(text: &[u16], options: usize) -> Vec<u16> {
    let mut value = text.to_vec();
    if options & compare::WIDTH_INSENSITIVE != 0 {
        value = unify_width(&value);
    }
    if options & compare::CASE_INSENSITIVE != 0 {
        value = text_rules::folded_case(&value);
    }
    if options & compare::DIACRITIC_INSENSITIVE != 0 {
        value = drop_accents(&value);
    }
    value
}

extern "C" fn lowercase(this: Id, _: Sel) -> Id {
    hand_out(&get(this).to_lowercase())
}

extern "C" fn uppercase(this: Id, _: Sel) -> Id {
    hand_out(&get(this).to_uppercase())
}

/// Starts every run of letters with a capital; apostrophes and accents don't end a run.
extern "C" fn capitalized(this: Id, _: Sel) -> Id {
    let text = get(this);
    let mut output = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(first) = rest.chars().next() {
        if !is_cased(first) {
            output.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let end = word_end(rest);
        // Lower-cased as a whole, because a final Greek sigma depends on what stands before it.
        let lower = rest[..end].to_lowercase();
        output.push_str(&text_rules::title_case(first));
        output.extend(lower.chars().skip(first.to_lowercase().count()));
        rest = &rest[end..];
    }
    hand_out(&output)
}

fn is_cased(character: char) -> bool {
    character.is_lowercase() || character.is_uppercase() || text_rules::title_case(character) != character.to_string()
}

/// Where the run of letters at the start of `text` ends.
fn word_end(text: &str) -> usize {
    let mut end = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((at, character)) = characters.next() {
        let apostrophe = matches!(character, '\'' | '\u{2019}');
        let letter_follows = characters.peek().is_some_and(|&(_, next)| is_cased(next));
        let stays_in_word =
            is_cased(character) || text_rules::is_mark(character as u32) || (apostrophe && letter_follows);
        if !stays_in_word {
            break;
        }
        end = at + character.len_utf8();
    }
    end
}

/// Gives full-width and half-width characters their ordinary width.
fn unify_width(text: &[u16]) -> Vec<u16> {
    let value = String::from_utf16_lossy(text);
    if !value.chars().any(|character| WIDTH_FORMS.contains(&character)) {
        return text.to_vec();
    }
    let mut output = Vec::with_capacity(text.len());
    for character in value.chars() {
        let mut buffer = [0u16; 2];
        let source = character.encode_utf16(&mut buffer);
        if WIDTH_FORMS.contains(&character) {
            output.extend(text_rules::normalized(source, Form::CompatibilityDecomposed));
        } else {
            output.extend_from_slice(source);
        }
    }
    text_rules::normalized(&output, Form::Composed)
}

fn drop_accents(text: &[u16]) -> Vec<u16> {
    if text_rules::is_ascii(text) {
        return text.to_vec();
    }
    let mut accents_drop = false;
    let mut kept = String::with_capacity(text.len());
    for character in String::from_utf16_lossy(&text_rules::normalized(text, Form::Decomposed)).chars() {
        if !text_rules::is_mark(character as u32) {
            accents_drop = character < ACCENTED_SCRIPTS_END;
        } else if accents_drop {
            continue;
        }
        kept.push(character);
    }
    let kept: Vec<u16> = kept.encode_utf16().collect();
    text_rules::normalized(&kept, Form::Composed)
}

extern "C" fn folding_with_options(this: Id, _: Sel, options: usize, _locale: Id) -> Id {
    hand_out_units(folded(&units(this), options))
}

extern "C" fn composed(this: Id, _: Sel) -> Id {
    hand_out_units(text_rules::normalized(&units(this), Form::Composed))
}

extern "C" fn decomposed(this: Id, _: Sel) -> Id {
    hand_out_units(text_rules::normalized(&units(this), Form::Decomposed))
}

extern "C" fn compatibility_composed(this: Id, _: Sel) -> Id {
    hand_out_units(text_rules::normalized(&units(this), Form::CompatibilityComposed))
}

extern "C" fn compatibility_decomposed(this: Id, _: Sel) -> Id {
    hand_out_units(text_rules::normalized(&units(this), Form::CompatibilityDecomposed))
}

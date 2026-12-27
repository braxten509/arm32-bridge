//! People's names as text: which part comes first, short names, initials, and names with marked parts.
//!
//! Used by `super::register`: `NSPersonNameComponentsFormatter`. Uses `super::names_reading` for names
//! in plain text, `crate::apple::core_data::string` and `crate::apple::shared::described`.
//!
//! Main parts, in order: `register`, `Writing` (the letters a name is written in), the pieces of a
//! name in order, initials, and the formatter's methods.

use super::names_reading::{read, NameParts};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, operations_extras::character_bounds};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self, Copied, Flag};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSPersonNameComponentsFormatterStyleShort`, `…Long` and `…Abbreviated`.
const SHORT: usize = 1;
const LONG: usize = 3;
const ABBREVIATED: usize = 4;
/// `NSPersonNameComponentsFormatterPhonetic`.
const PHONETIC: usize = 2;
const DELIMITER: &str = "delimiter";
const PART_KEY: &str = "NSPersonNameComponentKey";
/// Languages that say the family name first.
const FAMILY_FIRST: [&str; 6] = ["ja", "zh", "ko", "hu", "vi", "yue"];

const CLASSES: &[Described] = &[Described {
    name: "NSPersonNameComponentsFormatter",
    parent: "NSFormatter",
    properties: &[("style", Kind::Whole(0)), ("phonetic", Flag(false)), ("locale", Copied)],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let class = runtime::class_named("NSPersonNameComponentsFormatter");
    class_methods(
        class,
        &[(
            "localizedStringFromPersonNameComponents:style:options:",
            name_in_style as usize,
        )],
    );
    methods(
        class,
        &[
            ("locale", locale as usize),
            ("stringFromPersonNameComponents:", full_name as usize),
            ("stringForObjectValue:", full_name as usize),
            ("annotatedStringFromPersonNameComponents:", annotated_name as usize),
            ("personNameComponentsFromString:", name_from_text as usize),
            ("getObjectValue:forString:errorDescription:", value_from_text as usize),
        ],
    );
}

/// The letters a name is written in, as far as it changes how the name is put together.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Writing {
    Han,
    Hiragana,
    Katakana,
    Hangul,
    Arabic,
    /// Letters whose signs join them, like Thai and the scripts of India.
    Joining,
    /// Letters with capitals or that stand alone, like Latin, Greek, Cyrillic and Hebrew.
    Alphabet,
    /// Han with kana.
    Japanese,
    /// More than one kind, or a name that does not start with a letter.
    Mixed,
}

pub(super) fn writing_of_letter(letter: char) -> Option<Writing> {
    Some(match u32::from(letter) {
        0x3005 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF => Writing::Han,
        0x3041..=0x309F => Writing::Hiragana,
        0x30A1..=0x30FA | 0x30FC..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Writing::Katakana,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Writing::Hangul,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => Writing::Arabic,
        0x0900..=0x0DFF | 0x0E00..=0x0FFF | 0x1000..=0x109F | 0x1780..=0x17FF => Writing::Joining,
        _ if letter.is_alphabetic() => Writing::Alphabet,
        _ => return None,
    })
}

fn writing_of(text: &str) -> Option<Writing> {
    let first = text.trim_start().chars().next()?;
    if !first.is_alphabetic() {
        return Some(Writing::Mixed);
    }
    let kinds = text.chars().filter_map(writing_of_letter);
    kinds.reduce(joined_writing)
}

fn joined_writing(first: Writing, second: Writing) -> Writing {
    let japanese = |writing| {
        matches!(
            writing,
            Writing::Han | Writing::Hiragana | Writing::Katakana | Writing::Japanese
        )
    };
    match (first, second) {
        _ if first == second => first,
        _ if japanese(first) && japanese(second) => Writing::Japanese,
        _ => Writing::Mixed,
    }
}

type Piece = (&'static str, String);

/// A name with what decides how it is put together.
struct Name {
    parts: NameParts,
    writing: Writing,
    family_first: bool,
    /// How a name to say aloud is written, with a space also between kana.
    phonetic: bool,
}

impl Name {
    /// The name in `parts` for a reader of `language`.
    fn new(parts: NameParts, language: &str, phonetic: bool) -> Name {
        let main = [&parts.family, &parts.given, &parts.middle];
        let writing = main
            .into_iter()
            .filter_map(|part| writing_of(part))
            .reduce(joined_writing)
            .unwrap_or(Writing::Mixed);
        let own_order = !matches!(
            writing,
            Writing::Alphabet | Writing::Arabic | Writing::Joining | Writing::Mixed
        );
        Name {
            parts,
            writing,
            family_first: own_order || FAMILY_FIRST.contains(&language),
            phonetic,
        }
    }

    fn separator(&self) -> &'static str {
        match self.writing {
            _ if self.phonetic => " ",
            Writing::Katakana => "\u{30FB}",
            Writing::Han | Writing::Hiragana | Writing::Hangul | Writing::Japanese => "",
            _ => " ",
        }
    }

    /// The pieces that are there, in order and with what stands between them.
    fn pieces(&self, all: bool, middle: bool) -> Vec<Piece> {
        let parts = &self.parts;
        let given = [("givenName", &parts.given), ("middleName", &parts.middle)];
        let family = ("familyName", &parts.family);
        let main = match self.family_first {
            true => [family, given[0], given[1]],
            false => [given[0], given[1], family],
        };
        let mut order = main.to_vec();
        if all {
            order.insert(0, ("namePrefix", &parts.prefix));
            order.push(("nameSuffix", &parts.suffix));
        }
        order.retain(|(key, text)| !text.is_empty() && (middle || *key != "middleName"));
        let mut pieces: Vec<Piece> = Vec::new();
        for (key, text) in order {
            let separator = self.separator();
            if !pieces.is_empty() && !separator.is_empty() {
                pieces.push((DELIMITER, separator.into()));
            }
            pieces.push((key, text.clone()));
        }
        pieces
    }

    fn nickname(&self) -> Vec<Piece> {
        match self.parts.nickname.is_empty() {
            true => Vec::new(),
            false => vec![("nickname", self.parts.nickname.clone())],
        }
    }

    fn short(&self) -> Vec<Piece> {
        if !self.parts.nickname.is_empty() {
            return self.nickname();
        }
        let whole = !matches!(self.writing, Writing::Alphabet | Writing::Arabic | Writing::Joining);
        if whole || self.parts.given.is_empty() {
            return self.pieces(false, self.writing != Writing::Mixed);
        }
        vec![("givenName", self.parts.given.clone())]
    }

    fn long(&self) -> Vec<Piece> {
        match self.pieces(true, true) {
            pieces if pieces.is_empty() => self.nickname(),
            pieces => pieces,
        }
    }

    fn abbreviated(&self) -> Vec<Piece> {
        let medium = self.pieces(false, false);
        let only = |key: &str| {
            let found: Vec<Piece> = medium.iter().filter(|(own, _)| *own == key).cloned().collect();
            if found.is_empty() {
                medium.clone()
            } else {
                found
            }
        };
        let initials = |pieces: &[Piece]| -> Vec<Piece> {
            let letters = pieces
                .iter()
                .filter(|(key, text)| *key != DELIMITER && writing_of(text) != Some(Writing::Mixed));
            letters
                .filter_map(|(key, text)| Some((*key, first_character(text)?.to_uppercase())))
                .collect()
        };
        match self.writing {
            _ if medium.is_empty() => self.nickname(),
            Writing::Han => only("familyName"),
            Writing::Hangul => only("givenName"),
            Writing::Alphabet => initials(&medium),
            Writing::Joining => initials(&only("givenName")),
            Writing::Mixed if writing_of(&self.parts.family) == Some(Writing::Han) => only("familyName"),
            Writing::Mixed => {
                let plain = |text: &str| matches!(writing_of(text), Some(Writing::Alphabet | Writing::Mixed) | None);
                match initials(&medium) {
                    letters if !letters.is_empty() && plain(&self.parts.given) && plain(&self.parts.family) => letters,
                    _ => medium,
                }
            }
            _ => medium,
        }
    }

    fn in_style(&self, style: usize) -> Vec<Piece> {
        match style {
            SHORT => self.short(),
            LONG => self.long(),
            ABBREVIATED => self.abbreviated(),
            _ => self.pieces(false, false),
        }
    }
}

/// The first letter with the signs that belong to it.
fn first_character(text: &str) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let (start, end) = character_bounds(&units, 0);
    (end > start).then(|| String::from_utf16_lossy(&units[start..end]))
}

fn parts_of(name: Id) -> NameParts {
    let part = |key: &str| match runtime::send(name, key, &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    NameParts {
        prefix: part("namePrefix"),
        given: part("givenName"),
        middle: part("middleName"),
        family: part("familyName"),
        suffix: part("nameSuffix"),
        nickname: part("nickname"),
    }
}

fn pieces_of(name: Id, style: usize, phonetic: bool, locale: Id) -> Vec<Piece> {
    let name = match phonetic {
        true => runtime::send(name, "phoneticRepresentation", &[]),
        false => name,
    };
    if name == 0 {
        return Vec::new();
    }
    let language = string::get(runtime::send(locale, "languageCode", &[]));
    Name::new(parts_of(name), &language, phonetic).in_style(style)
}

fn is_name(name: Id) -> bool {
    runtime::is_kind_of(name, runtime::class_named("NSPersonNameComponents"))
}

fn joined(pieces: &[Piece]) -> Id {
    let text: String = pieces.iter().map(|(_, text)| text.as_str()).collect();
    counted::autorelease(string::make(&text))
}

fn current_locale() -> Id {
    runtime::send(runtime::class_named("NSLocale"), "autoupdatingCurrentLocale", &[])
}

/// The language the formatter writes for: the one it was given, or else the player's.
extern "C" fn locale(this: Id, _: Sel) -> Id {
    match crate::apple::shared::properties::property_get(this, "locale") {
        Some(own) if own != 0 => own as Id,
        _ => current_locale(),
    }
}

extern "C" fn name_in_style(_: Class, _: Sel, name: Id, style: usize, options: usize) -> Id {
    if name == 0 {
        return 0;
    }
    joined(&pieces_of(name, style, options & PHONETIC != 0, current_locale()))
}

fn formatted(this: Id, name: Id) -> Option<Vec<Piece>> {
    if !is_name(name) {
        return None;
    }
    let phonetic = runtime::send(this, "isPhonetic", &[]) & 0xFF != 0;
    let locale = runtime::send(this, "locale", &[]);
    Some(pieces_of(name, runtime::send(this, "style", &[]), phonetic, locale))
}

extern "C" fn full_name(this: Id, _: Sel, name: Id) -> Id {
    formatted(this, name).map_or(0, |pieces| joined(&pieces))
}

extern "C" fn annotated_name(this: Id, _: Sel, name: Id) -> Id {
    let Some(pieces) = formatted(this, name) else {
        return 0;
    };
    let made = |class: &str| runtime::send(runtime::class_named(class), "alloc", &[]);
    let whole = runtime::send(made("NSMutableAttributedString"), "init", &[]);
    for (key, text) in pieces {
        let marks = counted::autorelease(collections::dictionary_from(&[(
            string::hand_out(PART_KEY),
            string::hand_out(key),
        )]));
        let piece = runtime::send(
            made("NSAttributedString"),
            "initWithString:attributes:",
            &[string::hand_out(&text), marks],
        );
        runtime::send(whole, "appendAttributedString:", &[piece]);
        counted::release(piece);
    }
    counted::autorelease(whole)
}

extern "C" fn name_from_text(_: Id, _: Sel, text: Id) -> Id {
    if text == 0 {
        let reason = "-[NSPersonNameComponentsFormatter personNameComponentsFromString:]: nil string";
        collections::raise_named("NSInvalidArgumentException", reason.into());
        return 0;
    }
    let Some(parts) = read(&string::get(text)) else {
        return 0;
    };
    let name = runtime::send(runtime::class_named("NSPersonNameComponents"), "alloc", &[]);
    let name = runtime::send(name, "init", &[]);
    for (setter, part) in [
        ("setNamePrefix:", &parts.prefix),
        ("setGivenName:", &parts.given),
        ("setMiddleName:", &parts.middle),
        ("setFamilyName:", &parts.family),
        ("setNameSuffix:", &parts.suffix),
    ] {
        if !part.is_empty() {
            runtime::send(name, setter, &[string::make(part)]);
        }
    }
    counted::autorelease(name)
}

extern "C" fn value_from_text(this: Id, selector: Sel, value: *mut Id, text: Id, problem: *mut Id) -> bool {
    let name = if text == 0 {
        0
    } else {
        name_from_text(this, selector, text)
    };
    let target = if name == 0 { problem } else { value };
    if !target.is_null() {
        let answer = match name {
            0 => string::make("Person's name could not be detected"),
            name => name,
        };
        unsafe { *target = answer };
    }
    name != 0
}

//! `UITextChecker`: finds misspelled English words, guesses what was meant and goes on from a beginning.
//!
//! Used by `super::modern::register`. Uses `dictionary`, user defaults, `super::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, learned words, ignored words, words in a text, and checking.

mod dictionary;

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Where learned words stay between runs, as `UITextChecker` keeps them for every program.
const LEARNED: &str = "UITextCheckerLearnedWords";
/// `NSNotFound`.
const NOT_FOUND: usize = isize::MAX as usize;

/// An `NSRange`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    location: usize,
    length: usize,
}

pub(super) fn register() {
    let checker = define_class("UITextChecker", "NSObject", 8);
    methods(
        checker,
        &[
            (
                "rangeOfMisspelledWordInString:range:startingAt:wrap:language:",
                next_mistake as usize,
            ),
            ("guessesForWordRange:inString:language:", guesses as usize),
            (
                "completionsForPartialWordRange:inString:language:",
                completions as usize,
            ),
            ("ignoreWord:", ignore as usize),
            ("ignoredWords", ignored as usize),
            ("setIgnoredWords:", set_ignored as usize),
        ],
    );
    class_methods(
        checker,
        &[
            ("availableLanguages", languages as usize),
            ("learnWord:", learn as usize),
            ("unlearnWord:", unlearn as usize),
            ("hasLearnedWord:", has_learned as usize),
        ],
    );
}

// ----- Learned words -----

fn defaults() -> Id {
    runtime::send(runtime::class_named("NSUserDefaults"), "standardUserDefaults", &[])
}

fn learned() -> Vec<String> {
    let list = runtime::send(defaults(), "arrayForKey:", &[string::hand_out(LEARNED)]);
    if list == 0 {
        return Vec::new();
    }
    collections::array_items(list).into_iter().map(string::get).collect()
}

fn keep_learned(words: &[String]) {
    let list: Vec<Id> = words.iter().map(|word| string::hand_out(word)).collect();
    let parts = [collections::array_autoreleased(&list), string::hand_out(LEARNED)];
    runtime::send(defaults(), "setObject:forKey:", &parts);
}

extern "C" fn learn(_: Class, _: Sel, word: Id) {
    let mut words = learned();
    let word = string::get(word);
    if !word.is_empty() && !words.contains(&word) {
        words.push(word);
        keep_learned(&words);
    }
}

extern "C" fn unlearn(_: Class, _: Sel, word: Id) {
    let word = string::get(word);
    let mut words = learned();
    words.retain(|known| *known != word);
    keep_learned(&words);
}

extern "C" fn has_learned(_: Class, _: Sel, word: Id) -> bool {
    learned().contains(&string::get(word))
}

// ----- Ignored words -----

extern "C" fn ignored(this: Id, _: Sel) -> Id {
    match get_id(this, "ignoredWords") {
        0 => collections::array_autoreleased(&[]),
        words => words,
    }
}

extern "C" fn set_ignored(this: Id, _: Sel, words: Id) {
    let words = match words {
        0 => Vec::new(),
        words => collections::array_items(words),
    };
    property_set_object(this, "ignoredWords", collections::array_autoreleased(&words));
}

extern "C" fn ignore(this: Id, selector: Sel, word: Id) {
    if word == 0 {
        return;
    }
    let mut words = collections::array_items(ignored(this, selector));
    words.push(word);
    property_set_object(this, "ignoredWords", collections::array_autoreleased(&words));
}

// ----- Words in a text -----

/// The words of a text, by where they are in it. An apostrophe inside a word belongs to it; web and mail
/// addresses are left out.
fn words_of(units: &[u16]) -> Vec<std::ops::Range<usize>> {
    let is_letter = |at: usize| {
        let letter = units.get(at).and_then(|unit| char::from_u32(u32::from(*unit)));
        letter.is_some_and(char::is_alphanumeric)
    };
    let is_mark = |at: usize| matches!(units.get(at), Some(0x27 | 0x2019));
    let mut words = Vec::new();
    let mut at = 0;
    while at < units.len() {
        let start = at;
        while is_letter(at) || (at > start && is_mark(at) && is_letter(at + 1)) {
            at += 1;
        }
        let is_address = |mark: &[u8]| {
            let next = units.get(at..at + mark.len());
            next.is_some_and(|next| next.iter().zip(mark).all(|(unit, byte)| *unit == u16::from(*byte)))
        };
        if at > start && (is_address(b"://") || is_address(b"@")) {
            let is_space = |unit: &u16| char::from_u32(u32::from(*unit)).is_some_and(char::is_whitespace);
            at += units[at..].iter().take_while(|unit| !is_space(unit)).count();
        } else if at > start {
            words.push(start..at);
        }
        at += 1;
    }
    words
}

/// Whether a word is one to check at all: not a number, nor part of a name with digits.
fn is_checked(word: &str) -> bool {
    !word.chars().any(char::is_numeric)
}

// ----- Checking -----

extern "C" fn languages(_: Class, _: Sel) -> Id {
    let names: Vec<Id> = dictionary::languages()
        .map(|language| string::hand_out(language.name))
        .collect();
    collections::array_autoreleased(&names)
}

/// The first word spelled wrong in a part of the text, from a place on; then from the part's start, if wanted.
#[allow(clippy::too_many_arguments)]
extern "C" fn next_mistake(
    this: Id,
    _: Sel,
    text: Id,
    start: usize,
    length: usize,
    from: isize,
    wrap: bool,
    language: Id,
) -> Range {
    let nothing = Range {
        location: NOT_FOUND,
        length: 0,
    };
    let Some(language) = dictionary::language_named(&string::get(language)) else {
        return nothing;
    };
    let units = string::units(text);
    let end = start.saturating_add(length).min(units.len());
    let from = usize::try_from(from).unwrap_or(0).max(start);
    let mut known = learned();
    known.extend(collections::array_items(ignored(this, 0)).into_iter().map(string::get));
    let is_wrong = |place: &std::ops::Range<usize>| {
        let word = String::from_utf16_lossy(&units[place.clone()]);
        is_checked(&word) && !known.contains(&word) && !language.knows(&word)
    };
    let words = words_of(&units[..end]);
    let (before, after): (Vec<_>, Vec<_>) = words
        .into_iter()
        .filter(|place| place.start >= start)
        .partition(|place| place.start < from);
    let again = if wrap { before } else { Vec::new() };
    match after.into_iter().chain(again).find(is_wrong) {
        Some(place) => Range {
            location: place.start,
            length: place.len(),
        },
        None => nothing,
    }
}

/// The part of a text a range names.
fn part_of(text: Id, start: usize, length: usize) -> String {
    let units = string::units(text);
    let end = start.saturating_add(length).min(units.len());
    String::from_utf16_lossy(&units[start.min(end)..end])
}

fn list_of(words: &[String]) -> Id {
    let words: Vec<Id> = words.iter().map(|word| string::hand_out(word)).collect();
    collections::array_autoreleased(&words)
}

extern "C" fn guesses(_this: Id, _: Sel, start: usize, length: usize, text: Id, language: Id) -> Id {
    let language = dictionary::language_named(&string::get(language));
    let found = language.map(|language| language.guesses(&part_of(text, start, length)));
    list_of(&found.unwrap_or_default())
}

/// The words that go on from the part typed, those learned first, with a capital if the part has one.
extern "C" fn completions(_this: Id, _: Sel, start: usize, length: usize, text: Id, language: Id) -> Id {
    let typed = part_of(text, start, length);
    let part = typed.to_lowercase();
    if part.is_empty() {
        return list_of(&[]);
    }
    let mut found = learned();
    found.retain(|word| word.len() > part.len() && word.to_lowercase().starts_with(&part));
    if let Some(language) = dictionary::language_named(&string::get(language)) {
        found.extend(language.completions(&part));
    }
    if typed.starts_with(char::is_uppercase) {
        for word in &mut found {
            let mut letters = word.chars();
            let first: String = letters
                .next()
                .map(|letter| letter.to_uppercase().collect())
                .unwrap_or_default();
            *word = first + letters.as_str();
        }
    }
    list_of(&found)
}

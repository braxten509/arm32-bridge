//! Texts with a wording for each number, from a game's `.stringsdict` files.
//!
//! `"%#@apples@ left"` names a variable whose entry holds "one" = "%d apple" and "other" = "%d apples".
//! The bundle hands such a text out as an ordinary string that remembers its entry; formatting it
//! picks the wording for the number.
//!
//! Used by `core_data::foundation::bundle` (`make_localized`), `super::formatting` and the calls of
//! 32-bit games (`argument_codes`). Uses `super::plural_rules` and the dictionaries of `collections`.
//!
//! Main parts, in order: `make_localized`, `choose`, `argument_codes`, and the reading of the codes.

use super::{get, make, plural_rules};
use crate::apple::core_data::collections;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::varargs::Args;

const RULES: &str = "localizedRules";
const LANGUAGE: &str = "localizedRulesLanguage";
const FORMAT_KEY: &str = "NSStringLocalizedFormatKey";
const TYPE_KEY: &str = "NSStringFormatValueTypeKey";
/// Entries that hold a text for each device or each width, not for each number.
const DEVICE_KEY: &str = "NSStringDeviceSpecificRuleType";
const WIDTH_KEY: &str = "NSStringVariableWidthRuleType";
/// How deep wordings may name other variables.
const MOST_NESTED: usize = 8;

/// The text of one `.stringsdict` entry, remembering its wordings. Nothing for an entry without a text.
pub fn make_localized(entry: Id, language: &str) -> Option<Id> {
    for (kind, wanted) in [(DEVICE_KEY, &["iphone", "other"][..]), (WIDTH_KEY, &[][..])] {
        let choices = collections::dictionary_named(entry, kind);
        if choices == 0 {
            continue;
        }
        let known = wanted
            .iter()
            .map(|name| collections::dictionary_named(choices, name))
            .find(|&found| found != 0);
        // The widest text, for the entries by width.
        let widest = || {
            let pairs = collections::dictionary_pairs(choices);
            let width = |key: Id| get(key).parse::<u32>().unwrap_or(0);
            pairs
                .into_iter()
                .max_by_key(|&(key, _)| width(key))
                .map(|(_, text)| text)
        };
        let text = known.or_else(widest)?;
        return if super::is_string(text) {
            Some(text)
        } else {
            make_localized(text, language)
        };
    }
    let format = collections::dictionary_named(entry, FORMAT_KEY);
    if format == 0 {
        return None;
    }
    let text = make(&get(format));
    property_set_object(text, RULES, entry);
    property_set_object(text, LANGUAGE, make(language));
    Some(text)
}

/// Where the numbers of a format come from.
pub(super) enum Numbers {
    /// The slots of a variadic call.
    Slots(*const u64),
    /// An `NSArray` of `NSNumber`s.
    Objects(Vec<Id>),
}

impl Numbers {
    /// The number at `index`, read as its entry's type says.
    fn read(&self, index: usize, kind: &str) -> f64 {
        let object_value = |object: Id| match object {
            0 => 0.0,
            _ => get(runtime::send(object, "description", &[])).parse().unwrap_or(0.0),
        };
        match self {
            Numbers::Objects(objects) => objects.get(index).map_or(0.0, |&object| object_value(object)),
            Numbers::Slots(slots) => {
                let raw = Args::new(unsafe { slots.add(index) }).next();
                match kind.as_bytes().last() {
                    Some(b'@') => object_value(raw as Id),
                    Some(b'f' | b'F' | b'g' | b'G' | b'e' | b'E' | b'a' | b'A') => f64::from_bits(raw),
                    _ if kind.contains(['l', 'q', 'j', 'z', 't']) => match kind.ends_with('u') {
                        true => raw as f64,
                        false => raw as i64 as f64,
                    },
                    Some(b'u') => f64::from(raw as u32),
                    _ => f64::from(raw as i32),
                }
            }
        }
    }
}

struct Entry {
    rules: Id,
    language: String,
}

impl Entry {
    fn of(format: Id) -> Option<Entry> {
        let rules = property_get(format, RULES).filter(|&rules| rules != 0)? as Id;
        let language = get(property_get(format, LANGUAGE).unwrap_or(0) as Id);
        let language = language
            .split(['-', '_'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        Some(Entry { rules, language })
    }

    fn wording(&self, variable: Id, number: f64) -> Option<String> {
        let named = |name: &str| {
            let text = collections::dictionary_named(variable, name);
            (text != 0).then(|| get(text))
        };
        // "zero" is used for nothing at all in every language that has a text for it.
        let none = (number == 0.0).then(|| named("zero")).flatten();
        none.or_else(|| named(plural_rules::category(&self.language, number)))
            .or_else(|| named("other"))
    }

    /// Writes `text` with every variable replaced by its wording and every code numbered.
    /// `own` is the value a wording was picked for: its own codes show that value.
    fn expand(&self, text: &str, own: Option<usize>, next: &mut usize, depth: usize, numbers: &Numbers) -> String {
        let mut out = String::new();
        for piece in Piece::split(text) {
            match piece {
                Piece::Text(text) => out.push_str(text),
                Piece::Code { place, rest } => {
                    let index = place.or(own).unwrap_or_else(|| take(next));
                    out.push_str(&format!("%{}${rest}", index + 1));
                }
                Piece::Variable { place, name } => {
                    let index = place.unwrap_or_else(|| take(next));
                    let variable = collections::dictionary_named(self.rules, name);
                    if variable == 0 || depth >= MOST_NESTED {
                        continue;
                    }
                    let kind = get(collections::dictionary_named(variable, TYPE_KEY));
                    if let Some(wording) = self.wording(variable, numbers.read(index, &kind)) {
                        out.push_str(&self.expand(&wording, Some(index), next, depth + 1, numbers));
                    }
                }
            }
        }
        out
    }

    /// Notes the kind of value each place takes.
    fn collect(&self, text: &str, own: Option<usize>, next: &mut usize, depth: usize, kinds: &mut Vec<String>) {
        for piece in Piece::split(text) {
            let (index, kind, wording) = match piece {
                Piece::Text(_) => continue,
                Piece::Code { place, rest } => (place.or(own).unwrap_or_else(|| take(next)), rest.to_string(), None),
                Piece::Variable { place, name } => {
                    let variable = collections::dictionary_named(self.rules, name);
                    let kind = get(collections::dictionary_named(variable, TYPE_KEY));
                    let other = collections::dictionary_named(variable, "other");
                    (place.unwrap_or_else(|| take(next)), kind, Some(get(other)))
                }
            };
            if kinds.len() <= index {
                kinds.resize(index + 1, String::new());
            }
            if kinds[index].is_empty() {
                kinds[index] = if kind.is_empty() { "d".into() } else { kind };
            }
            if let Some(wording) = wording.filter(|_| depth < MOST_NESTED) {
                self.collect(&wording, Some(index), next, depth + 1, kinds);
            }
        }
    }
}

fn take(next: &mut usize) -> usize {
    *next += 1;
    *next - 1
}

/// Whether a format names variables; only then its entry is looked for.
fn names_variables(text: &str) -> bool {
    text.contains("#@")
}

/// The format with the wordings for its numbers put in; nothing for an ordinary format.
pub(super) fn choose(format: Id, text: &str, numbers: &Numbers) -> Option<String> {
    let entry = names_variables(text).then(|| Entry::of(format)).flatten()?;
    Some(entry.expand(text, None, &mut 0, 0, numbers))
}

/// The format's text for finding out which values it takes: `"%#@apples@"` becomes `"%d"`.
pub fn argument_codes(format: Id) -> String {
    let text = get(format);
    let Some(entry) = names_variables(&text).then(|| Entry::of(format)).flatten() else {
        return text;
    };
    let mut kinds = Vec::new();
    entry.collect(&text, None, &mut 0, 0, &mut kinds);
    let filled = |kind: &String| format!("%{}", if kind.is_empty() { "d" } else { kind });
    kinds.iter().map(filled).collect()
}

/// `gamebridge_formatForValues:`, for our Swift library, which puts the values in itself.
pub(super) extern "C" fn format_for_values(this: Id, _: Sel, numbers: Id) -> Id {
    match choose(this, &get(this), &Numbers::Objects(collections::array_items(numbers))) {
        Some(chosen) => make(&chosen),
        None => this,
    }
}

/// A part of a format.
enum Piece<'a> {
    /// Plain text, `"%%"` included.
    Text(&'a str),
    /// A code with its place from zero, if it names one; `rest` is what follows `%` and the place.
    Code { place: Option<usize>, rest: &'a str },
    /// `%#@name@`.
    Variable { place: Option<usize>, name: &'a str },
}

impl Piece<'_> {
    fn split(text: &str) -> Vec<Piece<'_>> {
        let mut pieces = Vec::new();
        let mut left = text;
        while let Some(at) = left.find('%') {
            if at > 0 {
                pieces.push(Piece::Text(&left[..at]));
            }
            let code = &left[at + 1..];
            if let Some(rest) = code.strip_prefix('%') {
                pieces.push(Piece::Text(&left[at..at + 2]));
                left = rest;
                continue;
            }
            let digits = code.bytes().take_while(u8::is_ascii_digit).count();
            let named = code[digits..].starts_with('$');
            let place = named.then(|| code[..digits].parse::<usize>().unwrap_or(1).saturating_sub(1));
            let rest = if named { &code[digits + 1..] } else { code };
            if let Some((name, after)) = rest.strip_prefix("#@").and_then(|name| name.split_once('@')) {
                pieces.push(Piece::Variable { place, name });
                left = after;
                continue;
            }
            let modifiers = rest
                .bytes()
                .take_while(|byte| b"0123456789-+ #'.*hlqLztj".contains(byte))
                .count();
            let Some(letter) = rest[modifiers..].chars().next() else {
                pieces.push(Piece::Text(&left[at..]));
                return pieces;
            };
            let end = modifiers + letter.len_utf8();
            pieces.push(Piece::Code {
                place,
                rest: &rest[..end],
            });
            left = &rest[end..];
        }
        if !left.is_empty() {
            pieces.push(Piece::Text(left));
        }
        pieces
    }
}

//! Turns the facts about a document into Apple's dictionary and back.
//!
//! Used by `super::{heading, web_writer}` and `crate::apple::core_data::attributed_documents`.
//! Uses `crate::apple::core_data::{collections, dates, string}`, colors, and the time zone of `services::system`.
//!
//! Main parts, in order: `find` and `number`, `wall_clock`, `to_dictionary`, and `from_dictionary`.

use super::heading::Facts;
use super::Fact;
use crate::apple::core_data::{collections, dates, string};
use crate::apple::graphics::drawing::{make_color, rgba_if_color};
use crate::apple::services::extras;
use crate::apple::services::system::time_zone;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;
const SECONDS_PER_DAY: i64 = 86_400;
const EDGES_TYPE: &str = "{UIEdgeInsets=dddd}";

/// Every fact Apple has a name for.
const NAMES: [&str; 34] = [
    "DocumentType",
    "UTI",
    "CharacterEncoding",
    "PaperSize",
    "PaperMargin",
    "TopMargin",
    "LeftMargin",
    "BottomMargin",
    "RightMargin",
    "ViewSize",
    "ViewZoom",
    "ViewMode",
    "ReadOnly",
    "BackgroundColor",
    "HyphenationFactor",
    "DefaultTabInterval",
    "TextLayoutSections",
    "TextScaling",
    "SourceTextScaling",
    "CocoaRTFVersion",
    "Converted",
    "DefaultAttributes",
    "NSTitleDocumentAttribute",
    "NSCompanyDocumentAttribute",
    "NSCopyrightDocumentAttribute",
    "NSSubjectDocumentAttribute",
    "NSAuthorDocumentAttribute",
    "NSKeywordsDocumentAttribute",
    "NSCommentDocumentAttribute",
    "NSEditorDocumentAttribute",
    "NSCreationTimeDocumentAttribute",
    "NSModificationTimeDocumentAttribute",
    "NSManagerDocumentAttribute",
    "NSCategoryDocumentAttribute",
];

pub(super) fn find<'a>(facts: &'a Facts, name: &str) -> Option<&'a Fact> {
    facts.iter().find(|(known, _)| *known == name).map(|(_, fact)| fact)
}

pub(super) fn number(facts: &Facts, name: &str) -> Option<f64> {
    match find(facts, name)? {
        Fact::Whole(value) => Some(*value as f64),
        Fact::Number(value) => Some(*value),
        _ => None,
    }
}

/// Year, month, day, hour, minute and second on the clock of this place.
pub(super) fn wall_clock(seconds: f64) -> [i64; 6] {
    let local = seconds.floor() as i64 + time_zone::offset_at(time_zone::default_zone(), seconds);
    let (year, month, day) = dates::civil_from_days(local.div_euclid(SECONDS_PER_DAY));
    let rest = local.rem_euclid(SECONDS_PER_DAY);
    [year, month, day, rest / 3600, rest / 60 % 60, rest % 60]
}

/// A new dictionary with all facts.
pub(in crate::apple::core_data) fn to_dictionary(facts: &Facts) -> Id {
    let mut pairs = Vec::new();
    for (name, fact) in facts {
        let value = match fact {
            Fact::Words(text) => string::make(text),
            Fact::WordList(words) => {
                let words: Vec<Id> = words.iter().map(|word| string::make(word)).collect();
                let list = collections::array_from(&words);
                words.into_iter().for_each(counted::release);
                list
            }
            Fact::Whole(value) => collections::number_int(*value),
            Fact::Number(value) => collections::number_float(*value),
            Fact::Size(width, height) => collections::value_with(collections::SIZE_TYPE, &[*width, *height]),
            Fact::Edges(edges) => collections::value_with(EDGES_TYPE, edges),
            Fact::Color(color) => make_color(*color),
            Fact::Moment(seconds) => counted::retain(extras::date(seconds - APPLE_START)),
        };
        pairs.push((string::make(name), value));
    }
    let dictionary = collections::dictionary_from(&pairs);
    for (name, value) in pairs {
        counted::release(name);
        counted::release(value);
    }
    dictionary
}

/// The facts a program gave for a document it wants written.
pub(in crate::apple::core_data) fn from_dictionary(dictionary: Id) -> Vec<(&'static str, Fact)> {
    if dictionary == 0 {
        return Vec::new();
    }
    let kind = |object: Id, class: &str| runtime::is_kind_of(object, runtime::class_named(class));
    let mut facts = Vec::new();
    for name in NAMES {
        let value = collections::dictionary_named(dictionary, name);
        if value == 0 {
            continue;
        }
        let fact = if string::is_string(value) {
            Fact::Words(string::get(value))
        } else if kind(value, "NSArray") {
            let words = collections::array_items(value)
                .into_iter()
                .filter(|&word| string::is_string(word));
            Fact::WordList(words.map(string::get).collect())
        } else if kind(value, "NSDate") {
            Fact::Moment(dates::date_seconds(value) + APPLE_START)
        } else if kind(value, "NSNumber") {
            match collections::number_is_float(value) {
                true => Fact::Number(collections::number_as_f64(value)),
                false => Fact::Whole(collections::number_as_i64(value)),
            }
        } else if let Some(color) = rgba_if_color(value) {
            Fact::Color(color)
        } else if name == "PaperMargin" {
            Fact::Edges(collections::value_struct(value))
        } else if kind(value, "NSValue") {
            let [width, height]: [f64; 2] = collections::value_struct(value);
            Fact::Size(width, height)
        } else {
            continue;
        };
        facts.push((name, fact));
    }
    facts
}

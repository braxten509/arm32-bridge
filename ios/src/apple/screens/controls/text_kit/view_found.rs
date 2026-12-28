//! Links, phone numbers, dates and addresses a text view finds in its text and lets the player tap.
//!
//! Used by `super::{view, settled, view_touches}`. Uses `core_data::regex::detector` for the searching.
//!
//! Main parts, in order: `register`, `found_in`, `with_found`, and `link_at`.
//!
//! As on Apple's phones only a text that can't be edited shows what was found in it.

use std::ops::Range as Units;
use std::sync::Arc;

use super::view::{changed_look, parts};
use crate::apple::core_data::dates::SINCE_1970;
pub use crate::apple::core_data::regex::detector::{self, Item};
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::drawing::Rich;
use crate::apple::screens::controls::helpers::get_flag;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TYPES: &str = "dataDetectorTypes";
/// Each `UIDataDetectorTypes` bit with what the detector calls it.
const KINDS: [(u64, u64); 5] = [
    (1, detector::PHONE),
    (1 << 1, detector::LINK),
    (1 << 2, detector::ADDRESS),
    (1 << 3, detector::DATE),
    (1 << 5, detector::TRANSIT),
];

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("dataDetectorTypes", types as usize),
            ("setDataDetectorTypes:", set_types as usize),
            ("isEditable", is_editable as usize),
            ("setEditable:", set_editable as usize),
        ],
    );
}

extern "C" fn types(this: Id, _: Sel) -> usize {
    property_get(this, TYPES).unwrap_or(0) as usize
}

extern "C" fn set_types(this: Id, _: Sel, types: usize) {
    if property_get(this, TYPES).unwrap_or(0) != types as u64 {
        property_set(this, TYPES, types as u64);
        changed_look(this);
    }
}

extern "C" fn is_editable(this: Id, _: Sel) -> bool {
    get_flag(this, "editable", true)
}

extern "C" fn set_editable(this: Id, selector: Sel, editable: bool) {
    let before = is_editable(this, selector);
    property_set(this, "editable", editable.into());
    if before != editable && types(this, selector) != 0 {
        changed_look(this);
    }
}

/// What the view shows of what is in the text, in order.
fn found_in(view: Id, units: &[u16]) -> Vec<(Units<usize>, Item)> {
    let types = property_get(view, TYPES).unwrap_or(0);
    if types == 0 || is_editable(view, 0) {
        return Vec::new();
    }
    let wanted = KINDS.iter().filter(|(bit, _)| types & bit != 0);
    let kinds = wanted.fold(0, |kinds, (_, kind)| kinds | kind);
    let whole = Range {
        location: 0,
        length: units.len(),
    };
    let found = detector::find_in(units, kinds, whole).into_iter();
    found
        .map(|(range, item)| (range.location..range.location + range.length, item))
        .collect()
}

/// The text with what was found in it marked as links.
pub(super) fn with_found(view: Id, mut rich: Rich) -> Rich {
    let found = found_in(view, &rich.units);
    if found.is_empty() {
        return rich;
    }
    let mut runs = Vec::new();
    for (units, style) in std::mem::take(&mut rich.runs) {
        let mut from = units.start;
        for (part, _) in &found {
            let (start, end) = (part.start.max(from), part.end.min(units.end));
            if start >= end {
                continue;
            }
            if from < start {
                runs.push((from..start, style.clone()));
            }
            let mut marked = style.clone();
            Arc::make_mut(&mut marked).link = true;
            runs.push((start..end, marked));
            from = end;
        }
        if from < units.end {
            runs.push((from..units.end, style));
        }
    }
    rich.runs = runs;
    rich
}

/// A link that was found at a letter: what the delegate hears, what to open, and where it is.
pub(super) struct FoundLink {
    pub(super) told: Id,
    pub(super) opens: Id,
    pub(super) range: Range,
}

pub(super) fn link_at(view: Id, unit: usize) -> Option<FoundLink> {
    let store = parts(view).store;
    let units: Vec<u16> = string::get(runtime::send(store, "string", &[]))
        .encode_utf16()
        .collect();
    let found = found_in(view, &units);
    let at = found.iter().position(|(range, _)| range.contains(&unit))?;
    let (range, item) = &found[at];
    let url = |text: &str| {
        runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:",
            &[string::hand_out(text)],
        )
    };
    // Apple names what has no address of its own by its place in the text.
    let own = format!("x-apple-data-detectors://{at}");
    let shown = || String::from_utf16_lossy(&units[range.clone()]);
    let (told, opens) = match item {
        Item::Link(link) => (link.clone(), link.clone()),
        Item::Phone(number) => {
            let number: String = number
                .chars()
                .filter(|sign| sign.is_ascii_digit() || "+;".contains(*sign))
                .collect();
            let link = format!("tel:{number}");
            (link.clone(), link)
        }
        Item::Address(_) => {
            let place: String = url_encoded(&shown().replace('\n', " "));
            (own, format!("http://maps.apple.com/?q={place}"))
        }
        Item::Date(seconds, _) => (own, format!("calshow:{}", seconds - SINCE_1970)),
        Item::Transit(_) => (
            own,
            format!("https://duckduckgo.com/?q=flight%20{}", url_encoded(&shown())),
        ),
    };
    Some(FoundLink {
        told: url(&told),
        opens: url(&opens),
        range: Range {
            location: range.start,
            length: range.len(),
        },
    })
}

fn url_encoded(text: &str) -> String {
    let code = |byte: u8| match byte {
        b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => char::from(byte).to_string(),
        other => format!("%{other:02X}"),
    };
    text.bytes().map(code).collect()
}

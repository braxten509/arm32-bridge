//! Reads the tables at the start of a Rich Text file: fonts, colors, lists, and facts about it.
//!
//! Used by `super::reader`.
//! Uses `super::{codes, nodes}`, `crate::apple::core_data::dates` and the time zone of `services::system`.
//!
//! Main parts, in order: `fonts`, `colors`, `exact_colors`, `lists`, `list_choices`, and `about`.

use std::collections::HashMap;

use super::codes;
use super::nodes::{first_word, plain_text, Node};
use super::{Color, Fact, ListLevel};
use crate::apple::core_data::dates;
use crate::apple::services::system::time_zone;

/// What `\cssrgb` counts as a full color.
const FULL_EXACT: f64 = 100_000.0;
const FULL_BYTE: f64 = 255.0;
/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;
const SECONDS_PER_DAY: i64 = 86_400;

pub(super) struct Font {
    pub(super) name: String,
    /// The Windows alphabet its letters are in, if it says.
    pub(super) page: Option<u32>,
}

pub(super) fn fonts(group: &[Node], page: u32, found: &mut HashMap<i32, Font>) {
    let mut number = None;
    let mut font_page = None;
    let mut start = 0;
    for (index, node) in group.iter().enumerate() {
        match node {
            Node::Group(inner) if !matches!(inner.first(), Some(Node::Word("*", _))) => fonts(inner, page, found),
            Node::Word("f", value) => {
                (number, font_page) = (*value, None);
                start = index + 1;
            }
            Node::Word("fcharset", value) => {
                font_page = codes::page_of_character_set(value.unwrap_or(0));
                start = index + 1;
            }
            Node::Byte(b';') => {
                let name: Vec<Node> = group[start..index]
                    .iter()
                    .filter_map(|node| match node {
                        Node::Byte(byte) => Some(Node::Byte(*byte)),
                        Node::Word(name @ ("u" | "uc"), value) => Some(Node::Word(name, *value)),
                        _ => None,
                    })
                    .collect();
                if let Some(number) = number.take() {
                    let name = plain_text(&name, font_page.unwrap_or(page)).trim().to_string();
                    found.insert(number, Font { name, page: font_page });
                }
            }
            _ => {}
        }
    }
}

/// The colors in order; an entry that names none is nothing.
pub(super) fn colors(group: &[Node]) -> Vec<Option<Color>> {
    let mut all = Vec::new();
    let mut parts = [None; 3];
    for node in group {
        match node {
            Node::Word("red", value) => parts[0] = *value,
            Node::Word("green", value) => parts[1] = *value,
            Node::Word("blue", value) => parts[2] = *value,
            Node::Byte(b';') => {
                let named = parts.iter().any(Option::is_some);
                let [red, green, blue] = parts.map(|part| f64::from(part.unwrap_or(0)) / FULL_BYTE);
                all.push(named.then_some([red, green, blue, 1.0]));
                parts = [None; 3];
            }
            _ => {}
        }
    }
    all
}

/// Apple's own table with finer colors, in the same order.
pub(super) fn exact_colors(group: &[Node]) -> Vec<Option<Color>> {
    let mut all = Vec::new();
    let mut parts: Vec<f64> = Vec::new();
    let mut is_gray = false;
    for node in group {
        match node {
            Node::Word("csgray" | "csgenericgray", _) => is_gray = true,
            Node::Word("c", Some(value)) => parts.push(f64::from(*value) / FULL_EXACT),
            Node::Byte(b';') => {
                all.push(match (is_gray, parts.as_slice()) {
                    (true, [gray]) => Some([*gray, *gray, *gray, 1.0]),
                    (true, [gray, opacity, ..]) => Some([*gray, *gray, *gray, *opacity]),
                    (false, [red, green, blue]) => Some([*red, *green, *blue, 1.0]),
                    (false, [red, green, blue, opacity, ..]) => Some([*red, *green, *blue, *opacity]),
                    _ => None,
                });
                parts.clear();
                is_gray = false;
            }
            _ => {}
        }
    }
    all
}

fn groups<'a, 'b>(nodes: &'b [Node<'a>], name: &'static str) -> impl Iterator<Item = &'b [Node<'a>]> {
    nodes.iter().filter_map(move |node| match node {
        Node::Group(inner) if first_word(inner) == Some(name) => Some(inner.as_slice()),
        _ => None,
    })
}

fn number(nodes: &[Node], wanted: &str) -> Option<i32> {
    nodes.iter().find_map(|node| match node {
        Node::Word(name, value) if *name == wanted => *value,
        _ => None,
    })
}

/// The lists by their number, each with its levels.
pub(super) fn lists(group: &[Node], page: u32) -> HashMap<i32, Vec<ListLevel>> {
    groups(group, "list")
        .filter_map(|list| {
            let levels = groups(list, "listlevel").map(|level| ListLevel {
                marker: groups(level, "levelmarker")
                    .next()
                    .map(|marker| plain_text(marker, page))
                    .unwrap_or_else(|| codes::marker_of_kind(number(level, "levelnfc").unwrap_or(0)).to_string()),
                start: number(level, "levelstartat").unwrap_or(1).into(),
            });
            Some((number(list, "listid")?, levels.collect()))
        })
        .collect()
}

/// Which list each `\ls` number stands for.
pub(super) fn list_choices(group: &[Node]) -> HashMap<i32, i32> {
    groups(group, "listoverride")
        .filter_map(|choice| Some((number(choice, "ls")?, number(choice, "listid")?)))
        .collect()
}

/// The title, the author and so on.
pub(super) fn about(group: &[Node], page: u32) -> Vec<(&'static str, Fact)> {
    let mut facts = Vec::new();
    for node in group {
        let Node::Group(inner) = node else { continue };
        let name = match first_word(inner) {
            Some("title") => "NSTitleDocumentAttribute",
            Some("subject") => "NSSubjectDocumentAttribute",
            Some("author") => "NSAuthorDocumentAttribute",
            Some("operator") => "NSEditorDocumentAttribute",
            Some("company") => "NSCompanyDocumentAttribute",
            Some("copyright") => "NSCopyrightDocumentAttribute",
            Some("manager") => "NSManagerDocumentAttribute",
            Some("category") => "NSCategoryDocumentAttribute",
            Some("doccomm") => "NSCommentDocumentAttribute",
            Some("keywords") => "NSKeywordsDocumentAttribute",
            Some("creatim") => "NSCreationTimeDocumentAttribute",
            Some("revtim") => "NSModificationTimeDocumentAttribute",
            _ => continue,
        };
        facts.push((
            name,
            match first_word(inner) {
                Some("creatim" | "revtim") => Fact::Moment(moment(inner)),
                Some("keywords") => Fact::WordList(
                    plain_text(inner, page)
                        .split(',')
                        .map(|word| word.trim().to_string())
                        .filter(|word| !word.is_empty())
                        .collect(),
                ),
                _ => Fact::Words(plain_text(inner, page)),
            },
        ));
    }
    facts
}

/// The time a group such as `\creatim\yr2020\mo2` tells, on the clock of this place.
fn moment(group: &[Node]) -> f64 {
    if let Some(exact) = number(group, "timesinceref") {
        return f64::from(exact) + APPLE_START;
    }
    let part = |name, otherwise| i64::from(number(group, name).unwrap_or(otherwise));
    let days = dates::days_from_civil(part("yr", 1970), part("mo", 1), part("dy", 1));
    let local = days * SECONDS_PER_DAY + part("hr", 0) * 3600 + part("min", 0) * 60 + part("sec", 0);
    dates::wall_to_unix(time_zone::default_zone(), local as f64)
}

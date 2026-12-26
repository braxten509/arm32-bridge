//! Writes how paragraphs are set, and the table of their lists.
//!
//! Used by `super::writer`.
//! Uses `super::codes` and `crate::apple::core_data::paragraphs::list` for the markers.
//!
//! Main parts, in order: `words`, and `Lists`.

use super::writer::whole;
use super::{codes, ListLevel, Paragraph, TWIPS};
use crate::apple::core_data::paragraphs::list;

/// How `\slmult1` counts one line.
const SINGLE_LINE: f64 = 240.0;
/// Twelve tabs, 28 points apart, which every new paragraph has.
const USUAL_TABS: i64 = 12;
const USUAL_TAB_DISTANCE: i64 = 560;
const LEVEL_INDENT: usize = 720;
/// Apple numbers the levels of the next list from the next hundred.
const LEVELS_PER_LIST: usize = 100;

fn usual_tabs() -> String {
    (1..=USUAL_TABS)
        .map(|number| format!("\\tx{}", number * USUAL_TAB_DISTANCE))
        .collect()
}

/// The words from `\pard` on, for lines of `width`.
pub(super) fn words(paragraph: Option<&Paragraph>, width: f64) -> String {
    let mut all = "\\pard".to_string();
    let Some(paragraph) = paragraph else {
        return all + &usual_tabs() + "\\pardirnatural\\partightenfactor0\n";
    };
    let all = &mut all;
    for tab in paragraph.tabs.as_deref().unwrap_or(&[]) {
        match tab.alignment {
            1 => add(all, "tqc\\tx", tab.place),
            2 => add(all, "tqr\\tx", tab.place),
            _ => add(all, "tx", tab.place),
        }
    }
    add(all, "pardeftab", paragraph.tab_interval);
    add(all, "li", paragraph.indent);
    add(all, "fi", paragraph.first_indent - paragraph.indent);
    let right = if paragraph.tail > 0.0 {
        width - paragraph.tail
    } else {
        -paragraph.tail
    };
    add(all, "ri", right);
    let (least, most) = (paragraph.least_height, paragraph.most_height);
    if paragraph.height_multiple != 0.0 {
        add(all, "sl", paragraph.height_multiple * SINGLE_LINE / TWIPS);
        add(all, "slmult", 1.0 / TWIPS);
        add(all, "slminimum", least);
        add(all, "slmaximum", most);
    } else if least == most {
        add(all, "sl", -least);
    } else {
        add(all, "sl", least);
        if least == 0.0 {
            all.push_str("\\sl0");
        }
        add(all, "slmaximum", most);
    }
    add(all, "slleading", paragraph.line_spacing);
    add(all, "sb", paragraph.before);
    add(all, "sa", paragraph.after);
    all.push_str(match paragraph.direction {
        1 => "\\rtlpar",
        0 => "",
        _ => "\\pardirnatural",
    });
    all.push_str(match (paragraph.alignment, paragraph.direction) {
        (1, _) => "\\qc",
        (2, _) | (4, 1) => "\\qr",
        (3, _) => "\\qj",
        _ => "",
    });
    if paragraph.hyphenation != 0.0 {
        all.push_str(&format!("\\parhyphenfactor{}", whole(paragraph.hyphenation * TWIPS)));
    }
    all.push_str("\\partightenfactor0\n");
    std::mem::take(all)
}

/// Adds a word with a length in points, unless that is zero.
fn add(all: &mut String, name: &str, points: f64) {
    if points != 0.0 {
        all.push_str(&format!("\\{name}{}", whole(points * TWIPS)));
    }
}

/// The lists of a document, each with the levels seen so far.
#[derive(Default)]
pub(super) struct Lists(Vec<Vec<ListLevel>>);

impl Lists {
    /// The number of the list these levels belong to, counted from 1.
    pub(super) fn number_of(&mut self, levels: &[ListLevel]) -> usize {
        // Another list starts where the outermost level is another one.
        let last = self.0.last_mut().filter(|known| known.first() == levels.first());
        match last {
            Some(known) => {
                let missing = levels.get(known.len()..).unwrap_or(&[]);
                known.extend_from_slice(missing);
            }
            None => self.0.push(levels.to_vec()),
        }
        self.0.len()
    }

    /// Both tables, or nothing without lists.
    pub(super) fn table(&self) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let mut table = "{\\*\\listtable".to_string();
        let mut choices = "{\\*\\listoverridetable".to_string();
        for (index, levels) in self.0.iter().enumerate() {
            let number = index + 1;
            table.push_str(&format!("{{\\list\\listtemplateid{number}\\listhybrid"));
            for (depth, level) in levels.iter().enumerate() {
                table.push_str(&level_words(level, depth, index * LEVELS_PER_LIST + depth + 1));
            }
            table.push_str(&format!("{{\\listname ;}}\\listid{number}}}"));
            choices.push_str(&format!(
                "{{\\listoverride\\listid{number}\\listoverridecount0\\ls{number}}}"
            ));
        }
        format!("{table}}}\n{choices}}}\n")
    }
}

fn level_words(level: &ListLevel, depth: usize, template: usize) -> String {
    let kind = codes::kind_of_marker(&level.marker);
    let marker = level.marker.replace('{', "\\{").replace('}', "\\}");
    let (before, after) = match (level.marker.split_once('{'), level.marker.split_once('}')) {
        (Some((before, _)), Some((_, after))) => (before, after),
        _ => (level.marker.as_str(), ""),
    };
    let is_counting = kind != codes::BULLET_KIND;
    let shown = list::marker(&level.marker, 1);
    let length = if is_counting {
        before.chars().count() + after.chars().count() + 1
    } else {
        shown.chars().count()
    };
    let place = before.chars().count() + 1;
    let (text, numbers) = if is_counting {
        (format!("{before}\\'{depth:02x}{after}"), format!("\\'{place:02x}"))
    } else {
        let signs: String = shown.chars().map(|sign| format!("\\u{} ", sign as u32)).collect();
        (format!("\\uc0{signs}"), String::new())
    };
    let indent = LEVEL_INDENT * (depth + 1);
    format!(
        "{{\\listlevel\\levelnfc{kind}\\levelnfcn{kind}\\leveljc0\\leveljcn0\\levelfollow0\\levelstartat{}\\levelspace360\
         \\levelindent0{{\\*\\levelmarker {marker}}}{{\\leveltext\\leveltemplateid{template}\\'{length:02x}{text};}}\
         {{\\levelnumbers{numbers};}}\\fi-360\\li{indent}\\lin{indent} }}",
        level.start
    )
}

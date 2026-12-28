//! Rich Text documents (`.rtf` and `.rtfd`): what a document holds, whoever reads or writes it.
//!
//! Used by `super::attributed_documents`, which reads and writes attributed strings.
//! Uses its own files: `reader`, `nodes`, `setting` and `table_reader` read, `writer`, `paragraph_writer` and
//! `heading` write, `web_writer` writes the same as a web page, and `attributes` and `facts` turn looks and facts into
//! Apple's objects and back.
//!
//! Main parts, in order: a color, the look of letters, the look of a paragraph, lists, and the whole document.

pub(super) mod attributes;
mod codes;
pub(super) mod facts;
mod heading;
mod nodes;
mod paragraph_writer;
mod reader;
mod setting;
mod table_reader;
#[cfg(feature = "own_tests")]
mod tests;
pub(super) mod web_writer;
pub(super) mod writer;

pub(super) use reader::read;

/// Red, green, blue and opacity, from 0 to 1.
pub(super) type Color = [f64; 4];

/// Twentieths of a point, the measure Rich Text counts in.
pub(super) const TWIPS: f64 = 20.0;

pub(super) const DEFAULT_FONT: &str = "Helvetica";
pub(super) const DEFAULT_SIZE: f64 = 12.0;
pub(super) const DEFAULT_TAB_INTERVAL: f64 = 36.0;

#[derive(Clone, PartialEq)]
pub(super) struct Shadow {
    pub(super) across: f64,
    pub(super) down: f64,
    pub(super) blur: f64,
    pub(super) color: Option<Color>,
}

/// How letters look. Without a font name, the text has no font of its own.
#[derive(Clone, PartialEq)]
pub(super) struct Look {
    pub(super) font: Option<String>,
    pub(super) size: f64,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) color: Option<Color>,
    pub(super) background: Option<Color>,
    /// Apple's line styles (`NSUnderlineStyle`); 0 for none.
    pub(super) underline: i64,
    pub(super) underline_color: Option<Color>,
    pub(super) strike: i64,
    pub(super) strike_color: Option<Color>,
    /// Points above the line, or below it.
    pub(super) rise: f64,
    /// 1 for small raised letters, -1 for small lowered ones.
    pub(super) raised: i64,
    /// Extra room after each letter; `Some(0)` turns off even the font's own.
    pub(super) kern: Option<f64>,
    pub(super) ligature: Option<i64>,
    pub(super) stroke_width: f64,
    pub(super) stroke_color: Option<Color>,
    pub(super) slant: f64,
    pub(super) expansion: f64,
    pub(super) shadow: Option<Shadow>,
    pub(super) link: Option<String>,
    /// Forced writing directions, the outermost first (`NSWritingDirection`).
    pub(super) directions: Vec<i64>,
    /// The attached file this letter stands for, by its name in the package.
    pub(super) attachment: Option<String>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            font: None,
            size: DEFAULT_SIZE,
            bold: false,
            italic: false,
            color: None,
            background: None,
            underline: 0,
            underline_color: None,
            strike: 0,
            strike_color: None,
            rise: 0.0,
            raised: 0,
            kern: None,
            ligature: None,
            stroke_width: 0.0,
            stroke_color: None,
            slant: 0.0,
            expansion: 0.0,
            shadow: None,
            link: None,
            directions: Vec::new(),
            attachment: None,
        }
    }
}

/// Where a tab goes: `NSTextAlignment` (0 left, 1 middle, 2 right) and points from the edge.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Tab {
    pub(super) alignment: i64,
    pub(super) place: f64,
    /// Lines numbers up at their decimal point.
    pub(super) decimal: bool,
}

/// One level of a list: its marker, such as `{disc}` or `{decimal}.`, and its first number.
#[derive(Clone, PartialEq)]
pub(super) struct ListLevel {
    pub(super) marker: String,
    pub(super) start: i64,
}

/// How a paragraph is set. Lengths are in points.
#[derive(Clone, PartialEq)]
pub(super) struct Paragraph {
    /// `NSTextAlignment`: 0 left, 1 middle, 2 right, 3 both edges, 4 by language.
    pub(super) alignment: i64,
    pub(super) first_indent: f64,
    pub(super) indent: f64,
    pub(super) tail: f64,
    pub(super) before: f64,
    pub(super) after: f64,
    pub(super) line_spacing: f64,
    pub(super) least_height: f64,
    pub(super) most_height: f64,
    pub(super) height_multiple: f64,
    pub(super) hyphenation: f64,
    /// `NSWritingDirection`: -1 by language, 0 to the right, 1 to the left.
    pub(super) direction: i64,
    /// Nothing for the usual tabs.
    pub(super) tabs: Option<Vec<Tab>>,
    pub(super) tab_interval: f64,
    pub(super) lists: Vec<ListLevel>,
}

impl Default for Paragraph {
    fn default() -> Paragraph {
        Paragraph {
            alignment: 4,
            first_indent: 0.0,
            indent: 0.0,
            tail: 0.0,
            before: 0.0,
            after: 0.0,
            line_spacing: 0.0,
            least_height: 0.0,
            most_height: 0.0,
            height_multiple: 0.0,
            hyphenation: 0.0,
            direction: -1,
            tabs: None,
            tab_interval: 0.0,
            lists: Vec::new(),
        }
    }
}

/// Text that looks the same from its first letter to its last.
pub(super) struct Piece {
    pub(super) text: String,
    pub(super) look: Look,
    pub(super) paragraph: Option<Paragraph>,
}

/// A fact about a document, such as its title or the size of its paper.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Fact {
    Words(String),
    WordList(Vec<String>),
    Whole(i64),
    Number(f64),
    /// Width and height.
    Size(f64, f64),
    /// Top, left, bottom, right.
    Edges([f64; 4]),
    Color(Color),
    /// Seconds since the start of 1970.
    Moment(f64),
}

/// A document: its text and the facts about it, by Apple's names.
#[derive(Default)]
pub(super) struct Document {
    pub(super) pieces: Vec<Piece>,
    pub(super) facts: Vec<(&'static str, Fact)>,
}

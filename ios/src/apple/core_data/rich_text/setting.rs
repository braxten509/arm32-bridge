//! What each Rich Text word changes about letters and paragraphs.
//!
//! Used by `super::reader`, which keeps one `Setting` for every open group.
//! Uses `super::{codes, table_reader}`.
//!
//! Main parts, in order: `Tables`, `Setting`, its colors, words about letters, and words about paragraphs.

use std::collections::HashMap;

use super::table_reader::Font;
use super::{codes, Color, ListLevel, Look, Paragraph, Shadow, Tab, DEFAULT_FONT, DEFAULT_SIZE, TWIPS};

const BLACK: Color = [0.0, 0.0, 0.0, 1.0];
const HALF_POINTS: f64 = 2.0;
const QUARTER_POINTS: f64 = 4.0;
const THOUSANDTHS: f64 = 1000.0;
/// How `\slmult1` counts one line.
const SINGLE_LINE: f64 = 240.0;
const FULL_BYTE: f64 = 255.0;
/// Shadows without their own measures lie this far off, in points.
const SHADOW_DISTANCE: f64 = 3.0;
const DOUBLE_LINE: i64 = 9;

/// What the tables at the start of the file say.
#[derive(Default)]
pub(super) struct Tables {
    pub(super) fonts: HashMap<i32, Font>,
    pub(super) colors: Vec<Option<Color>>,
    pub(super) exact_colors: Vec<Option<Color>>,
    pub(super) lists: HashMap<i32, Vec<ListLevel>>,
    pub(super) list_choices: HashMap<i32, i32>,
    pub(super) default_font: i32,
    /// The Windows alphabet of the whole file.
    pub(super) page: u32,
    pub(super) tab_interval: f64,
}

impl Tables {
    fn color(&self, index: i32) -> Option<Color> {
        let index = usize::try_from(index).ok()?;
        match self.exact_colors.get(index) {
            Some(exact) => *exact,
            None => self.colors.get(index).copied().flatten(),
        }
    }

    /// For lines and backgrounds, where the first color means black.
    fn color_or_black(&self, index: i32) -> Option<Color> {
        match index {
            0 => Some(self.color(index).unwrap_or(BLACK)),
            _ => self.color(index),
        }
    }
}

/// How the text of a group looks at one moment.
#[derive(Clone)]
pub(super) struct Setting {
    pub(super) look: Look,
    /// Nothing until a word speaks of paragraphs.
    pub(super) paragraph: Option<Paragraph>,
    pub(super) page: u32,
    /// How many letters stand in for one `\u`.
    pub(super) replaced: i32,
    right_margin: f64,
    line_height: f64,
    counts_lines: bool,
    tab_alignment: (i64, bool),
    list: i32,
    list_level: i32,
}

impl Setting {
    pub(super) fn new(page: u32) -> Setting {
        Setting {
            look: Look::default(),
            paragraph: None,
            page,
            replaced: 1,
            right_margin: 0.0,
            line_height: 0.0,
            counts_lines: false,
            tab_alignment: (0, false),
            list: 0,
            list_level: 0,
        }
    }

    /// The paragraph as it ends, on paper with room for lines of `width`.
    pub(super) fn finished_paragraph(&self, tables: &Tables, width: f64) -> Option<Paragraph> {
        let mut paragraph = self.paragraph.clone()?;
        // The first line is measured from the edge, not from the other lines.
        paragraph.first_indent += paragraph.indent;
        if self.right_margin != 0.0 {
            paragraph.tail = width - self.right_margin;
        }
        if self.counts_lines {
            paragraph.height_multiple = self.line_height.abs() / SINGLE_LINE;
        } else if self.line_height > 0.0 {
            paragraph.least_height = self.line_height / TWIPS;
        } else if self.line_height < 0.0 {
            paragraph.least_height = -self.line_height / TWIPS;
            paragraph.most_height = paragraph.least_height;
        }
        let list = tables.list_choices.get(&self.list);
        if let Some(levels) = list.and_then(|number| tables.lists.get(number)) {
            let count = self.list_level.max(0) as usize + 1;
            paragraph.lists = levels.iter().take(count).cloned().collect();
        }
        Some(paragraph)
    }

    /// Obeys one word; false if it is not about looks.
    pub(super) fn apply(&mut self, word: &str, number: Option<i32>, tables: &Tables) -> bool {
        self.apply_to_letters(word, number, tables) || self.apply_to_paragraph(word, number, tables)
    }

    fn choose_font(&mut self, number: i32, tables: &Tables) {
        let font = tables.fonts.get(&number);
        self.look.font = Some(font.map_or(DEFAULT_FONT.to_string(), |font| font.name.clone()));
        self.page = font.and_then(|font| font.page).unwrap_or(tables.page);
    }

    fn apply_to_letters(&mut self, word: &str, number: Option<i32>, tables: &Tables) -> bool {
        let on = number != Some(0);
        let value = number.unwrap_or(0);
        let amount = f64::from(value);
        let look = &mut self.look;
        match word {
            "f" => self.choose_font(value, tables),
            "plain" => {
                self.look = Look {
                    link: look.link.take(),
                    ..Look::default()
                };
                self.choose_font(tables.default_font, tables);
            }
            "fs" => look.size = number.map_or(DEFAULT_SIZE, |_| amount / HALF_POINTS),
            "fsmilli" => look.size = amount / THOUSANDTHS,
            "b" => look.bold = on,
            "i" => look.italic = on,
            "cf" => look.color = tables.color(value),
            "cb" => look.background = tables.color_or_black(value),
            // Apple reads this word, but shows nothing.
            "highlight" => {}
            "ulnone" => look.underline = 0,
            "ulc" => look.underline_color = tables.color_or_black(value),
            "strike" | "striked" => {
                look.strike = match (on, word) {
                    (false, _) => 0,
                    (true, "strike") => 1,
                    (true, _) => DOUBLE_LINE,
                };
                if !on {
                    look.strike_color = None;
                }
            }
            "strikestyle" => look.strike = value.into(),
            "strikec" => look.strike_color = tables.color_or_black(value),
            "super" => look.raised = i64::from(on),
            "sub" => look.raised = -i64::from(on),
            "nosupersub" => look.raised = 0,
            "up" => look.rise = amount / HALF_POINTS,
            "dn" => look.rise = -amount / HALF_POINTS,
            "expnd" => look.kern = (value != 0).then_some(amount / QUARTER_POINTS),
            "expndtw" => look.kern = (value != 0).then_some(amount / TWIPS),
            "kerning" if !on => look.kern = look.kern.or(Some(0.0)),
            "kerning" => look.kern = look.kern.filter(|&kern| kern != 0.0),
            "CocoaLigature" => look.ligature = Some(value.into()),
            "strokewidth" => look.stroke_width = amount / TWIPS,
            "strokec" => look.stroke_color = tables.color_or_black(value),
            "obliqueness" => look.slant = amount / (THOUSANDTHS * HALF_POINTS),
            "expansion" => look.expansion = amount / (THOUSANDTHS * HALF_POINTS),
            "shad" => {
                look.shadow = on.then_some(Shadow {
                    across: SHADOW_DISTANCE,
                    down: SHADOW_DISTANCE,
                    blur: 0.0,
                    color: None,
                })
            }
            "shadx" | "shady" | "shadr" | "shado" | "shadc" => {
                let Some(shadow) = &mut look.shadow else { return true };
                match word {
                    "shadx" => shadow.across = amount / TWIPS,
                    "shady" => shadow.down = -amount / TWIPS,
                    "shadr" => shadow.blur = amount / TWIPS,
                    "shado" => shadow.color.get_or_insert(BLACK)[3] = amount / FULL_BYTE,
                    _ => {
                        let opacity = shadow.color.map_or(1.0, |color| color[3]);
                        let [red, green, blue, _] = tables.color_or_black(value).unwrap_or(BLACK);
                        shadow.color = Some([red, green, blue, opacity]);
                    }
                }
            }
            _ => match codes::LINES.iter().find(|(name, _)| *name == word) {
                Some(&(_, line)) => look.underline = if on { line } else { 0 },
                None => return false,
            },
        }
        true
    }

    fn apply_to_paragraph(&mut self, word: &str, number: Option<i32>, tables: &Tables) -> bool {
        let value = number.unwrap_or(0);
        let points = f64::from(value) / TWIPS;
        match word {
            "pard" | "trowd" => {
                self.right_margin = 0.0;
                self.line_height = 0.0;
                self.counts_lines = false;
                self.tab_alignment = (0, false);
                self.list = 0;
                self.list_level = 0;
                self.paragraph = Some(fresh_paragraph(tables));
                return true;
            }
            // Without a list, these say nothing about how the paragraph is set.
            "sl" => self.line_height = value.into(),
            "slmult" => self.counts_lines = value != 0,
            "ri" => self.right_margin = points,
            "ls" => self.list = value,
            "ilvl" => self.list_level = value,
            "tqr" => self.tab_alignment = (2, false),
            "tqc" => self.tab_alignment = (1, false),
            "tqdec" => self.tab_alignment = (2, true),
            "intbl" | "ql" | "qc" | "qr" | "qj" | "li" | "fi" | "sb" | "sa" | "slminimum" | "slmaximum"
            | "slleading" | "parhyphenfactor" | "rtlpar" | "ltrpar" | "pardirnatural" | "tx" | "pardeftab" => {}
            _ => return false,
        }
        let paragraph = self.paragraph.get_or_insert_with(|| fresh_paragraph(tables));
        match word {
            "ql" => paragraph.alignment = 0,
            "qc" => paragraph.alignment = 1,
            "qr" => paragraph.alignment = 2,
            "qj" => paragraph.alignment = 3,
            "li" => paragraph.indent = points,
            "fi" => paragraph.first_indent = points,
            "sb" => paragraph.before = points,
            "sa" => paragraph.after = points,
            "slminimum" => paragraph.least_height = points,
            "slmaximum" => paragraph.most_height = points,
            "slleading" => paragraph.line_spacing = points,
            "parhyphenfactor" => paragraph.hyphenation = points,
            "rtlpar" => paragraph.direction = 1,
            "ltrpar" => paragraph.direction = 0,
            "pardirnatural" => paragraph.direction = -1,
            "pardeftab" => paragraph.tab_interval = points,
            "tx" => {
                let (alignment, decimal) = std::mem::take(&mut self.tab_alignment);
                paragraph.tabs.get_or_insert_default().push(Tab {
                    alignment,
                    place: points,
                    decimal,
                });
            }
            _ => {}
        }
        true
    }
}

/// A paragraph as `\pard` leaves it.
fn fresh_paragraph(tables: &Tables) -> Paragraph {
    Paragraph {
        alignment: 0,
        direction: 0,
        tabs: Some(Vec::new()),
        tab_interval: tables.tab_interval,
        ..Paragraph::default()
    }
}

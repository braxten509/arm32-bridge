//! Reads a Rich Text file into pieces of text that look the same.
//!
//! Used by `crate::apple::core_data::attributed_documents`.
//! Uses `super::{codes, nodes, setting, table_reader}`.
//!
//! Main parts, in order: `read`, the `Reader` with its text, and how it enters groups and obeys words.

use super::nodes::{first_word, plain_text, split, Node};
use super::setting::{Setting, Tables};
use super::{codes, table_reader};
use super::{Color, Document, Fact, Look, Piece, DEFAULT_TAB_INTERVAL, TWIPS};

/// Cocoa's error numbers: a file that breaks off, and one that is something else.
const BROKEN_FILE: isize = 259;
const WRONG_KIND: isize = 256;
const WINDOWS_WESTERN: u32 = 1252;
const MAC_ROMAN_PAGE: u32 = 10000;
/// The version Apple tells for files its own programs did not write.
const FOREIGN_VERSION: i64 = 80;
/// The factor for `\hyphauto1` alone.
const USUAL_HYPHENATION: f64 = 0.9_f32 as f64;
const PERCENT: f64 = 100.0;
/// A letter that stands for an attached file.
const ATTACHMENT: u16 = 0xFFFC;
const FIRST_DIRECTION_SIGN: u16 = 0x202A;
const END_OF_DIRECTION: u16 = 0x202C;
const LAST_DIRECTION_SIGN: u16 = 0x202E;

/// The document in `source`, or the number of Cocoa's error.
pub(in crate::apple::core_data) fn read(source: &[u8]) -> Result<Document, isize> {
    if !source.starts_with(b"{\\rtf") {
        return Err(WRONG_KIND);
    }
    let nodes = split(source).ok_or(BROKEN_FILE)?;
    let mut reader = Reader::new();
    reader.walk(&nodes);
    Ok(reader.finish())
}

struct Reader {
    tables: Tables,
    facts: Vec<(&'static str, Fact)>,
    pieces: Vec<(Vec<u16>, Look, Option<usize>)>,
    /// How each paragraph is set; pieces name them by number.
    paragraphs: Vec<super::Paragraph>,
    /// The first piece of the paragraph that is being read.
    paragraph_start: usize,
    bytes: Vec<u8>,
    /// Letters still to leave out after a `\u`.
    skip: i32,
    directions: Vec<i64>,
    paper: [f64; 2],
    /// Top, left, bottom, right.
    margins: [f64; 4],
    version: Option<i64>,
    has_info: bool,
    view: [f64; 2],
}

impl Reader {
    fn new() -> Reader {
        Reader {
            tables: Tables {
                page: WINDOWS_WESTERN,
                tab_interval: DEFAULT_TAB_INTERVAL,
                ..Tables::default()
            },
            facts: Vec::new(),
            pieces: Vec::new(),
            paragraphs: Vec::new(),
            paragraph_start: 0,
            bytes: Vec::new(),
            skip: 0,
            directions: Vec::new(),
            paper: [612.0, 792.0],
            margins: [72.0, 90.0, 72.0, 90.0],
            version: None,
            has_info: false,
            view: [0.0; 2],
        }
    }

    /// Goes through all groups, inner ones where they stand.
    fn walk(&mut self, nodes: &[Node]) {
        let mut setting = Setting::new(self.tables.page);
        let mut outer = Vec::new();
        let mut current = nodes.iter();
        loop {
            let Some(node) = current.next() else {
                self.flush(&setting);
                match outer.pop() {
                    Some((rest, before)) => (current, setting) = (rest, before),
                    None => break,
                }
                continue;
            };
            match node {
                Node::Byte(_) if self.skip > 0 => self.skip -= 1,
                Node::Byte(byte) => self.bytes.push(*byte),
                Node::Word(name, number) => {
                    self.flush(&setting);
                    self.obey(name, *number, &mut setting);
                }
                Node::Group(inner) => {
                    self.flush(&setting);
                    self.skip = 0;
                    let mut inside = setting.clone();
                    if let Some(shown) = self.enter(inner, &mut inside) {
                        outer.push((std::mem::replace(&mut current, shown.iter()), setting));
                        setting = inside;
                    }
                }
            }
        }
        self.end_paragraph(&setting);
    }

    /// The part of a group whose text belongs to the document, if any.
    fn enter<'a, 'b>(&mut self, group: &'b [Node<'a>], setting: &mut Setting) -> Option<&'b [Node<'a>]> {
        if let Some(Node::Group(inner)) = group.first() {
            if first_word(inner) == Some("NeXTGraphic") {
                let words = inner.iter().skip(1);
                let name: Vec<Node> = words
                    .map_while(|node| match node {
                        Node::Byte(byte) => Some(Node::Byte(*byte)),
                        Node::Word(name @ ("u" | "uc" | "{" | "}" | "\\"), number) => Some(Node::Word(name, *number)),
                        _ => None,
                    })
                    .collect();
                setting.look.attachment = Some(plain_text(&name, self.tables.page).trim().to_string());
                self.push(&[ATTACHMENT], &setting.look);
                return None;
            }
        }
        let page = self.tables.page;
        match first_word(group) {
            Some("fonttbl") => table_reader::fonts(group, page, &mut self.tables.fonts),
            Some("colortbl") => self.tables.colors = table_reader::colors(group),
            Some("expandedcolortbl") => self.tables.exact_colors = table_reader::exact_colors(group),
            Some("listtable") => self.tables.lists = table_reader::lists(group, page),
            Some("listoverridetable") => self.tables.list_choices = table_reader::list_choices(group),
            Some("info") => {
                self.has_info = true;
                self.facts.extend(table_reader::about(group, page));
            }
            Some("background") => {
                if let Some(color) = background(group) {
                    self.facts.push(("BackgroundColor", Fact::Color(color)));
                }
            }
            Some("field") => return self.enter_field(group, setting),
            Some(
                "stylesheet" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
                | "footerf" | "footnote" | "annotation" | "pict" | "listtext" | "pntext" | "object",
            ) => {}
            _ if matches!(group.first(), Some(Node::Word("*", _))) => {}
            _ => return Some(group),
        }
        None
    }

    /// Of a field only its result is text; an address in it makes that a link.
    fn enter_field<'a, 'b>(&mut self, field: &'b [Node<'a>], setting: &mut Setting) -> Option<&'b [Node<'a>]> {
        let mut result = None;
        for node in field {
            let Node::Group(inner) = node else { continue };
            match first_word(inner) {
                Some("fldinst") => {
                    let order = plain_text(inner, self.tables.page);
                    if let Some(target) = order.trim().strip_prefix("HYPERLINK") {
                        let target = target.trim();
                        let quoted = target.strip_prefix('"').and_then(|rest| rest.split('"').next());
                        let plain = || target.split_whitespace().next().unwrap_or("");
                        setting.look.link = Some(quoted.unwrap_or_else(plain).to_string());
                    }
                }
                Some("fldrslt") => result = Some(inner.as_slice()),
                _ => {}
            }
        }
        result
    }

    fn obey(&mut self, word: &str, number: Option<i32>, setting: &mut Setting) {
        if let Some(sign) = codes::sign(word) {
            if self.skip > 0 {
                self.skip -= 1;
                return;
            }
            let units: Vec<u16> = sign.encode_utf16().collect();
            self.push(&units, &setting.look);
            if sign == "\n" {
                self.end_paragraph(setting);
            }
            return;
        }
        self.skip = 0;
        match (word, number) {
            ("uc", _) => setting.replaced = number.unwrap_or(1),
            ("u", Some(unit)) => {
                self.push(&[unit as u16], &setting.look);
                self.skip = setting.replaced;
            }
            _ if setting.apply(word, number, &self.tables) => {}
            _ => self.obey_for_document(word, number, setting),
        }
    }

    fn obey_for_document(&mut self, word: &str, number: Option<i32>, setting: &mut Setting) {
        let value = i64::from(number.unwrap_or(0));
        let points = value as f64 / TWIPS;
        let page = match word {
            "ansicpg" => u32::try_from(value).ok(),
            "mac" => Some(MAC_ROMAN_PAGE),
            "pc" => Some(437),
            "pca" => Some(850),
            _ => None,
        };
        if let Some(page) = page {
            self.tables.page = page;
            setting.page = page;
        }
        match word {
            "cocoartf" => {
                self.version = Some(value);
                self.tables.tab_interval = 0.0;
            }
            "deff" => self.tables.default_font = value as i32,
            "deftab" => self.tables.tab_interval = points,
            "paperw" => self.paper[0] = points,
            "paperh" => self.paper[1] = points,
            "margt" => self.margins[0] = points,
            "margl" => self.margins[1] = points,
            "margb" => self.margins[2] = points,
            "margr" => self.margins[3] = points,
            "vieww" => self.view[0] = points,
            "viewh" => self.view[1] = points,
            "viewkind" => self.set("ViewMode", Fact::Whole(value)),
            "viewscale" => self.set("ViewZoom", Fact::Number(value as f64)),
            "readonlydoc" => self.set("ReadOnly", Fact::Whole(value)),
            "cocoatextscaling" => self.set("TextScaling", Fact::Whole(value)),
            "hyphauto" if value != 0 => self.set("HyphenationFactor", Fact::Number(USUAL_HYPHENATION)),
            "hyphauto" => self.set("HyphenationFactor", Fact::Number(0.0)),
            "hyphfactor" => self.set("HyphenationFactor", Fact::Number(value as f64 / PERCENT)),
            _ => {}
        }
    }

    fn set(&mut self, name: &'static str, fact: Fact) {
        self.facts.retain(|(known, _)| *known != name);
        self.facts.push((name, fact));
    }

    /// Turns the bytes read so far into letters.
    fn flush(&mut self, setting: &Setting) {
        if !self.bytes.is_empty() {
            let text = codes::text_of(&std::mem::take(&mut self.bytes), setting.page);
            let units: Vec<u16> = text.encode_utf16().collect();
            self.push(&units, &setting.look);
        }
    }

    fn push(&mut self, units: &[u16], look: &Look) {
        for &unit in units {
            match unit {
                END_OF_DIRECTION => drop(self.directions.pop()),
                FIRST_DIRECTION_SIGN..=LAST_DIRECTION_SIGN => self.directions.push(match unit {
                    FIRST_DIRECTION_SIGN => 0,
                    0x202B => 1,
                    0x202D => 2,
                    _ => 3,
                }),
                _ => {
                    let same = self.pieces.len() > self.paragraph_start
                        && self.pieces.last().is_some_and(|(_, last, _)| {
                            look.attachment.is_none()
                                && last.directions == self.directions
                                && (last == look || self.is_same_but_directions(last, look))
                        });
                    if !same {
                        let mut look = look.clone();
                        look.directions = self.directions.clone();
                        self.pieces.push((Vec::new(), look, None));
                    }
                    if let Some((text, _, _)) = self.pieces.last_mut() {
                        text.push(unit);
                    }
                }
            }
        }
    }

    /// Whether only the directions, which a group's own look never holds, tell two looks apart.
    fn is_same_but_directions(&self, kept: &Look, fresh: &Look) -> bool {
        !self.directions.is_empty()
            && *kept
                == Look {
                    directions: self.directions.clone(),
                    ..fresh.clone()
                }
    }

    /// The words about a paragraph count for all of it, also for the text before them.
    fn end_paragraph(&mut self, setting: &Setting) {
        let width = self.paper[0] - self.margins[1] - self.margins[3];
        if let Some(paragraph) = setting.finished_paragraph(&self.tables, width) {
            if self.paragraphs.last() != Some(&paragraph) {
                self.paragraphs.push(paragraph);
            }
            let number = self.paragraphs.len() - 1;
            for (_, _, set) in &mut self.pieces[self.paragraph_start..] {
                *set = Some(number);
            }
        }
        self.paragraph_start = self.pieces.len();
    }

    fn finish(mut self) -> Document {
        let [top, left, bottom, right] = self.margins;
        let tabs = self.tables.tab_interval;
        let mut usual = vec![
            ("DocumentType", Fact::Words("NSRTF".to_string())),
            ("UTI", Fact::Words("public.rtf".to_string())),
            ("PaperSize", Fact::Size(self.paper[0], self.paper[1])),
            ("PaperMargin", Fact::Edges(self.margins)),
            ("TopMargin", Fact::Number(top)),
            ("LeftMargin", Fact::Number(left)),
            ("BottomMargin", Fact::Number(bottom)),
            ("RightMargin", Fact::Number(right)),
            ("DefaultTabInterval", Fact::Number(tabs)),
            ("HyphenationFactor", Fact::Number(0.0)),
        ];
        if !self.pieces.is_empty() {
            usual.push(("TextScaling", Fact::Whole(1)));
        }
        if !self.has_info || self.version.is_some() {
            let version = self.version.unwrap_or(FOREIGN_VERSION);
            usual.push(("CocoaRTFVersion", Fact::Whole(version)));
        }
        if self.view != [0.0; 2] {
            usual.push(("ViewSize", Fact::Size(self.view[0], self.view[1])));
        }
        for (name, fact) in usual {
            if !self.facts.iter().any(|(known, _)| *known == name) {
                self.facts.push((name, fact));
            }
        }
        let paragraphs = self.paragraphs;
        let pieces = self.pieces.into_iter().map(|(text, look, paragraph)| Piece {
            text: String::from_utf16_lossy(&text),
            look,
            paragraph: paragraph.map(|number| paragraphs[number].clone()),
        });
        Document {
            pieces: pieces.collect(),
            facts: self.facts,
        }
    }
}

/// The color of the page, which hides in the properties of a drawn shape.
fn background(group: &[Node]) -> Option<Color> {
    for node in group {
        let Node::Group(inner) = node else { continue };
        let mut parts = inner.iter().filter_map(|node| match node {
            Node::Group(part) => Some((first_word(part)?, plain_text(part, WINDOWS_WESTERN))),
            _ => None,
        });
        if first_word(inner) == Some("sp") {
            let named = parts.next().is_some_and(|(_, name)| name.trim() == "fillColor");
            if let (true, Some(value)) = (
                named,
                parts.next().and_then(|(_, value)| value.trim().parse::<u32>().ok()),
            ) {
                let part = |shift: u32| f64::from((value >> shift) & 0xFF) / 255.0;
                return Some([part(0), part(8), part(16), 1.0]);
            }
        } else if let Some(color) = background(inner) {
            return Some(color);
        }
    }
    None
}

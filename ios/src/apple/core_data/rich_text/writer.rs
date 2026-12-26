//! Writes a document as Rich Text, the way Apple's own programs do.
//!
//! Used by `crate::apple::core_data::attributed_documents`.
//! Uses `super::{codes, heading, paragraph_writer}`.
//!
//! Main parts, in order: `write`, the `Writer`, its fonts and colors, paragraphs, the words for a change of look, and
//! letters.

use super::paragraph_writer::{self, Lists};
use super::{codes, heading, Color, Document, Look, Paragraph, Shadow, TWIPS};
use crate::apple::core_data::text_encodings;

const HALF_POINTS: f64 = 2.0;
const QUARTER_POINTS: f64 = 4.0;
const THOUSANDTHS: f64 = 1000.0;
const FULL_BYTE: f64 = 255.0;
const PLAIN_LINE: i64 = 1;
const DOUBLE_LINE: i64 = 9;
const ATTACHMENT: char = '\u{FFFC}';
/// What stands in a package's text where a file is attached.
const ATTACHMENT_MARK: char = '\u{AC}';
const END_OF_DIRECTION: u32 = 0x202C;

/// The whole file. Attached files are only mentioned in a package's text.
pub(in crate::apple::core_data) fn write(document: &Document, in_package: bool) -> Vec<u8> {
    let mut writer = Writer {
        in_package,
        text: String::new(),
        fonts: Vec::new(),
        colors: Vec::new(),
        lists: Lists::default(),
        now: None,
        last_was_unicode: false,
        must_say_color: false,
    };
    let width = heading::text_width(&document.facts);
    let paragraphs = split_paragraphs(document);
    let mut set: Option<&Option<Paragraph>> = None;
    for (paragraph, segments) in &paragraphs {
        if set != Some(paragraph) {
            writer.begin_paragraph(paragraph.as_ref(), width);
            set = Some(paragraph);
        }
        writer.paragraph(paragraph.as_ref(), segments);
    }
    let first = paragraphs.first().and_then(|(paragraph, _)| paragraph.as_ref());
    let tab_interval = first.map_or(0.0, |paragraph| paragraph.tab_interval);
    let mut all = heading::write(
        &document.facts,
        &writer.fonts,
        &writer.colors,
        &writer.lists.table(),
        tab_interval,
    );
    all.push_str(&writer.text);
    all.push('}');
    // Everything is ASCII but the mark, which is one byte in the file.
    all.chars().map(|letter| letter as u32 as u8).collect()
}

type Segment<'a> = (String, &'a Look);

/// The text by paragraphs, each set the way its first letter is.
pub(super) fn split_paragraphs(document: &Document) -> Vec<(Option<Paragraph>, Vec<Segment<'_>>)> {
    let mut all: Vec<(Option<Paragraph>, Vec<Segment>)> = Vec::new();
    let mut is_new = true;
    for piece in &document.pieces {
        let text = piece.text.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n");
        for part in text.split_inclusive('\n') {
            if is_new {
                all.push((piece.paragraph.clone(), Vec::new()));
            }
            if let Some((_, segments)) = all.last_mut() {
                segments.push((part.to_string(), &piece.look));
            }
            is_new = part.ends_with('\n');
        }
    }
    all
}

struct Writer {
    in_package: bool,
    text: String,
    fonts: Vec<String>,
    colors: Vec<Color>,
    lists: Lists,
    /// The look the words so far have set.
    now: Option<Look>,
    last_was_unicode: bool,
    /// Whether `\pard` came since a color was named, which must then be named again.
    must_say_color: bool,
}

impl Writer {
    fn font_number(&mut self, name: &str) -> usize {
        let known = self.fonts.iter().position(|font| font == name);
        known.unwrap_or_else(|| {
            self.fonts.push(name.to_string());
            self.fonts.len() - 1
        })
    }

    /// Number 0 is for no color of its own; number 1 is always white.
    fn color_number(&mut self, color: Option<Color>) -> usize {
        let Some(color) = color else { return 0 };
        let known = self.colors.iter().position(|known| *known == color);
        2 + known.unwrap_or_else(|| {
            self.colors.push(color);
            self.colors.len() - 1
        })
    }

    fn begin_paragraph(&mut self, paragraph: Option<&Paragraph>, width: f64) {
        self.text.push_str(&paragraph_writer::words(paragraph, width));
        self.must_say_color = true;
    }

    fn paragraph(&mut self, paragraph: Option<&Paragraph>, segments: &[Segment]) {
        let lists = paragraph.map_or(&[][..], |paragraph| &paragraph.lists);
        if !lists.is_empty() {
            let number = self.lists.number_of(lists);
            self.text.push_str(&format!("\\ls{number}\\ilvl{}", lists.len() - 1));
        }
        let mut open_link: Option<(&String, Option<Look>)> = None;
        for (index, (text, look)) in segments.iter().enumerate() {
            if let Some((target, before)) = &open_link {
                if look.link.as_ref() != Some(target) {
                    self.text.push_str("}}");
                    self.now.clone_from(before);
                    open_link = None;
                }
            }
            if let (None, Some(target)) = (&open_link, &look.link) {
                let address = target.replace(' ', "%20").replace('"', "%22");
                let address = address.replace('\\', "\\\\").replace('{', "\\{").replace('}', "\\}");
                self.text.push_str(&format!(
                    "{{\\field{{\\*\\fldinst{{HYPERLINK \"{address}\"}}}}{{\\fldrslt "
                ));
                open_link = Some((target, self.now.clone()));
            }
            self.change_to(look);
            let marker = (index == 0 && !lists.is_empty()).then(|| marker_end(text)).flatten();
            let rest = match marker {
                Some(end) => {
                    self.text.push_str("{\\listtext");
                    self.text.push_str(&marker_text(&text[..end]));
                    self.text.push('}');
                    &text[end..]
                }
                None => text,
            };
            for &direction in &look.directions {
                self.text.push_str(&format!("\\uc0\\u{} ", direction_sign(direction)));
            }
            self.letters(rest, look);
            for _ in &look.directions {
                self.text.push_str(&format!("\\uc0\\u{END_OF_DIRECTION} "));
            }
        }
        if let Some((_, before)) = open_link {
            self.text.push_str("}}");
            self.now = before;
        }
    }

    /// Writes the words that lead from the look so far to a new one.
    fn change_to(&mut self, look: &Look) {
        self.last_was_unicode = false;
        let before = self.now.take();
        let is_first = before.is_none();
        let before = before.unwrap_or_default();
        self.change_font(&before, look, is_first);
        if std::mem::take(&mut self.must_say_color) || is_first || before.color != look.color {
            let number = self.color_number(look.color);
            self.word("cf", number);
        }
        if before.background != look.background {
            let number = self.color_number(look.background).max(1);
            self.word("cb", number);
        }
        if before.kern != look.kern {
            let kern = look.kern.unwrap_or(0.0);
            let (quarters, twips) = (whole(kern * QUARTER_POINTS), whole(kern * TWIPS));
            self.text.push_str(&match look.kern {
                None => "\\kerning1\\expnd0\\expndtw0 ".to_string(),
                Some(0.0) => "\\expnd0\\expndtw0\\kerning0\n".to_string(),
                Some(_) => format!("\\kerning1\\expnd{quarters}\\expndtw{twips}\n"),
            });
        }
        if before.raised != look.raised {
            self.text.push_str(match look.raised.signum() {
                1 => "\\super ",
                -1 => "\\sub ",
                _ => "\\nosupersub ",
            });
        }
        if before.rise != look.rise {
            let name = if look.rise < 0.0 { "dn" } else { "up" };
            self.word(name, whole(look.rise.abs() * HALF_POINTS));
        }
        self.change_lines(&before, look);
        if (before.stroke_width, before.stroke_color) != (look.stroke_width, look.stroke_color) {
            let outline = if look.stroke_width > 0.0 { "outl" } else { "outl0" };
            let width = whole(look.stroke_width * TWIPS);
            self.text.push_str(&format!("\\{outline}\\strokewidth{width} "));
            if look.stroke_width != 0.0 {
                let number = self.color_number(look.stroke_color);
                self.word("strokec", number);
            }
        }
        if before.slant != look.slant {
            self.word("obliqueness", whole(look.slant * THOUSANDTHS * HALF_POINTS));
        }
        if before.expansion != look.expansion {
            self.word("expansion", whole(look.expansion * THOUSANDTHS * HALF_POINTS));
        }
        if before.ligature != look.ligature {
            self.word("CocoaLigature", look.ligature.unwrap_or(1));
        }
        if before.shadow != look.shadow {
            self.change_shadow(look.shadow.as_ref());
        }
        self.now = Some(look.clone());
    }

    fn word(&mut self, name: &str, value: impl std::fmt::Display) {
        self.text.push_str(&format!("\\{name}{value} "));
    }

    fn change_font(&mut self, before: &Look, look: &Look, is_first: bool) {
        let mut words = String::new();
        let name = |look: &Look| look.font.clone().unwrap_or(super::DEFAULT_FONT.to_string());
        if is_first || name(before) != name(look) {
            let number = self.font_number(&name(look));
            words.push_str(&format!("\\f{number}"));
        }
        for (name, was, is) in [("i", before.italic, look.italic), ("b", before.bold, look.bold)] {
            if was != is {
                words.push_str(&format!("\\{name}{}", if is { "" } else { "0" }));
            }
        }
        if is_first || before.size != look.size {
            let halves = look.size * HALF_POINTS;
            words.push_str(&format!("\\fs{}", halves.floor() as i64));
            if halves.fract() != 0.0 {
                words.push_str(&format!("\\fsmilli{}", whole(look.size * THOUSANDTHS)));
            }
        }
        if !words.is_empty() {
            self.text.push_str(&format!("\n{words} "));
        }
    }

    fn change_lines(&mut self, before: &Look, look: &Look) {
        let color_changes = look.underline != 0 && before.underline_color != look.underline_color;
        if before.underline != look.underline || color_changes {
            let name = codes::LINES.iter().find(|(_, line)| *line == look.underline);
            self.text.push_str(&match (look.underline, name) {
                (0, _) => "\\ulnone ".to_string(),
                (_, Some((name, _))) => format!("\\{name} "),
                (_, None) => "\\ul ".to_string(),
            });
            if look.underline != 0 {
                let number = self.color_number(look.underline_color);
                self.word("ulc", number);
            }
        }
        let color_changes = look.strike != 0 && before.strike_color != look.strike_color;
        if before.strike != look.strike || color_changes {
            self.text.push_str(&match look.strike {
                0 => "\\strike0\\striked0 ".to_string(),
                PLAIN_LINE => "\\strike ".to_string(),
                DOUBLE_LINE => "\\striked1 ".to_string(),
                other => format!("\\strike \\strikestyle{other} "),
            });
            if look.strike != 0 {
                let number = self.color_number(look.strike_color);
                self.word("strikec", number);
            }
        }
    }

    fn change_shadow(&mut self, shadow: Option<&Shadow>) {
        let Some(shadow) = shadow else {
            return self.text.push_str("\\shad0 ");
        };
        let [red, green, blue, opacity] = shadow.color.unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let number = self.color_number(Some([red, green, blue, 1.0]));
        self.text.push_str(&format!(
            "\\shad\\shadx{}\\shady{}\\shadr{}\\shado{} \\shadc{number} ",
            whole(shadow.across * TWIPS),
            whole(-shadow.down * TWIPS),
            whole(shadow.blur * TWIPS),
            whole(opacity * FULL_BYTE),
        ));
    }

    fn letters(&mut self, text: &str, look: &Look) {
        for letter in text.chars() {
            let mut is_unicode = false;
            match letter {
                '\n' => self.text.push_str("\\\n"),
                '\u{C}' => self.text.push_str("\\page "),
                '{' | '}' | '\\' => {
                    self.text.push('\\');
                    self.text.push(letter);
                }
                ATTACHMENT => {
                    if let (true, Some(name)) = (self.in_package, &look.attachment) {
                        let name = escaped(name);
                        self.text.push_str(&format!(
                            "{{{{\\NeXTGraphic {name} \\width0 \\height0 \\appleattachmentpadding0 \\appleembedtype0 \
                             \\appleaqc\n}}{ATTACHMENT_MARK}}}"
                        ));
                    }
                }
                _ if letter.is_ascii() => self.text.push(letter),
                _ => {
                    is_unicode = one_byte(letter).is_none();
                    if is_unicode && !self.last_was_unicode {
                        self.text.push_str("\\uc0");
                    }
                    self.text.push_str(&coded(letter));
                }
            }
            self.last_was_unicode = is_unicode;
        }
    }
}

/// Where the marker of a list item ends, which stands between two tabs.
pub(super) fn marker_end(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('\t')?;
    rest.find('\t').map(|place| place + 2)
}

/// A list item's marker, whose letters outside ASCII are always written by their Unicode numbers.
fn marker_text(marker: &str) -> String {
    let mut all = String::new();
    for letter in marker.chars() {
        match letter {
            '{' | '}' | '\\' => all.extend(['\\', letter]),
            _ if letter.is_ascii() => all.push(letter),
            _ => {
                all.push_str("\\uc0");
                all.push_str(&by_unicode(letter));
            }
        }
    }
    all
}

fn direction_sign(direction: i64) -> u32 {
    match direction {
        0 => 0x202A,
        1 => 0x202B,
        2 => 0x202D,
        _ => 0x202E,
    }
}

pub(super) fn whole(value: f64) -> i64 {
    value.round() as i64
}

fn one_byte(letter: char) -> Option<u8> {
    let mut units = [0; 2];
    let bytes = text_encodings::write(letter.encode_utf16(&mut units), codes::WINDOWS_LATIN, false)?;
    bytes.first().copied()
}

/// A letter outside ASCII, by its Windows byte or by its Unicode numbers.
fn coded(letter: char) -> String {
    if let Some(byte) = one_byte(letter) {
        return format!("\\'{byte:02x}");
    }
    by_unicode(letter)
}

fn by_unicode(letter: char) -> String {
    let mut units = [0; 2];
    let units = letter.encode_utf16(&mut units);
    units.iter().map(|unit| format!("\\u{unit} ")).collect()
}

/// Text without looks, such as a title.
pub(super) fn escaped(text: &str) -> String {
    let mut all = String::new();
    for letter in text.chars() {
        match letter {
            '{' | '}' | '\\' => all.extend(['\\', letter]),
            _ if letter.is_ascii() => all.push(letter),
            _ => {
                if one_byte(letter).is_none() {
                    all.push_str("\\uc0");
                }
                all.push_str(&coded(letter));
            }
        }
    }
    all
}

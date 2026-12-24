//! Turns a piece of HTML into plain text with a style for every stretch of it.
//!
//! Used by `super::attributed_documents` to build the attributed string a game asks for with
//! `NSHTMLTextDocumentType`. Uses `core_foundation`'s Windows-1252 table.
//!
//! It reads the HTML that games put into labels: paragraphs, headings, lists, line breaks, links,
//! bold, italic, underline, strikethrough, `<font>` and inline `style="..."` settings. Style
//! sheets (`<style>`) and CSS classes are not applied; `parse` reports when it met one.
//!
//! Main parts, in order: size and mark constants, the result types, `parse`, the tag and text
//! reader, and the helpers for attributes, CSS values, colours and character references.

use crate::apple::core_data::core_foundation::WINDOWS_LATIN1_HIGH;

/// The size WebKit's importer gives text that asks for none.
const DEFAULT_SIZE: f64 = 12.0;
/// Heading sizes `h1` to `h6`, as multiples of the text around them.
const HEADING_SCALES: [f64; 6] = [2.0, 1.5, 1.17, 1.0, 0.83, 0.67];
/// `<font size="1">` to `<font size="7">` in points.
const FONT_TAG_SIZES: [f64; 7] = [10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0];
/// `<font size="3">`, which `+1` and `-1` count from.
const FONT_TAG_BASE: i64 = 3;
const BIGGER_SCALE: f64 = 1.2;
const PERCENT: f64 = 100.0;
/// The character `<br>` puts into the text (`NSLineSeparatorCharacter`).
const LINE_BREAK: char = '\u{2028}';
const PARAGRAPH_BREAK: char = '\n';
/// The blue of an unvisited link.
const LINK_COLOR: [f64; 4] = [0.0, 0.0, 238.0 / 255.0, 1.0];
/// `NSTextAlignment` values.
const ALIGN_LEFT: isize = 0;
const ALIGN_CENTER: isize = 1;
const ALIGN_RIGHT: isize = 2;
const ALIGN_JUSTIFIED: isize = 3;
/// The longest character reference looked at, between `&` and `;`.
const LONGEST_REFERENCE: usize = 10;

/// How one stretch of text looks.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct TextStyle {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strikethrough: bool,
    pub(super) size: f64,
    /// The CSS family name, or `None` for the default serif face.
    pub(super) family: Option<String>,
    /// Red, green, blue and alpha; `None` is black.
    pub(super) color: Option<[f64; 4]>,
    pub(super) link: Option<String>,
    /// An `NSTextAlignment`, or `None` when the HTML asks for none.
    pub(super) alignment: Option<isize>,
}

/// A stretch of text with one style.
pub(super) struct Piece {
    pub(super) text: String,
    pub(super) style: TextStyle,
}

/// What `parse` read.
pub(super) struct Document {
    pub(super) pieces: Vec<Piece>,
    /// Whether the HTML had a style sheet or CSS class, which is not applied.
    pub(super) has_style_sheet: bool,
}

/// An element that is still open.
struct Open {
    name: String,
    style: TextStyle,
    preformatted: bool,
}

#[derive(Default)]
struct Reader {
    pieces: Vec<Piece>,
    open: Vec<Open>,
    /// White space waiting for the next letter, with the style it was written in.
    space: Option<TextStyle>,
    /// One entry per open list: `None` for bullets, else the number of items so far.
    lists: Vec<Option<usize>>,
    has_style_sheet: bool,
}

/// Reads `html` into styled text.
pub(super) fn parse(html: &str) -> Document {
    let mut reader = Reader::default();
    reader.open.push(Open {
        name: String::new(),
        style: TextStyle {
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            size: DEFAULT_SIZE,
            family: None,
            color: None,
            link: None,
            alignment: None,
        },
        preformatted: false,
    });
    let mut rest = html;
    while !rest.is_empty() {
        let Some(start) = rest.find('<') else {
            reader.text(rest);
            break;
        };
        reader.text(&rest[..start]);
        rest = reader.markup(&rest[start..]);
    }
    Document {
        pieces: reader.pieces,
        has_style_sheet: reader.has_style_sheet,
    }
}

impl Reader {
    /// Reads the markup at the start of `rest` (which begins with `<`) and gives what follows it.
    fn markup<'a>(&mut self, rest: &'a str) -> &'a str {
        if let Some(comment) = rest.strip_prefix("<!--") {
            return comment.find("-->").map_or("", |end| &comment[end + 3..]);
        }
        let inside = &rest[1..];
        let closing = inside.starts_with('/');
        let inside = if closing { &inside[1..] } else { inside };
        if inside.starts_with(['!', '?']) {
            return inside.find('>').map_or("", |end| &inside[end + 1..]);
        }
        if !inside.starts_with(|first: char| first.is_ascii_alphabetic()) {
            // A `<` that starts no tag is an ordinary letter.
            self.text("<");
            return &rest[1..];
        }
        let name_end = inside
            .find(|character: char| !character.is_ascii_alphanumeric())
            .unwrap_or(inside.len());
        let name = inside[..name_end].to_ascii_lowercase();
        let (attributes, after) = read_attributes(&inside[name_end..]);
        if closing {
            self.close(&name);
            return after;
        }
        if matches!(name.as_str(), "script" | "style" | "title") {
            // Their content is not text of the document.
            self.has_style_sheet |= name == "style";
            let lower = after.to_ascii_lowercase();
            let Some(end) = lower.find(&format!("</{name}")) else {
                return "";
            };
            return after[end..].find('>').map_or("", |last| &after[end + last + 1..]);
        }
        self.start(name, &attributes);
        after
    }

    /// Opens the element `name`.
    fn start(&mut self, name: String, attributes: &[(String, String)]) {
        let attribute = |wanted: &str| {
            attributes
                .iter()
                .find(|(key, _)| key == wanted)
                .map(|(_, value)| value.as_str())
        };
        self.has_style_sheet |= attribute("class").is_some();
        match name.as_str() {
            "br" => {
                self.space = None;
                let style = self.current().style.clone();
                self.push(LINE_BREAK, &style);
                return;
            }
            "img" | "hr" | "meta" | "link" | "input" | "wbr" | "area" | "base" | "col" | "source" => {
                if name == "hr" {
                    self.end_paragraph();
                }
                return;
            }
            _ => {}
        }
        if is_block(&name) {
            // A block ends an open paragraph, and a list item ends the one before it.
            if self.current().name == "p" || (name == "li" && self.current().name == "li") {
                self.open.pop();
            }
            self.end_paragraph();
        }
        let mut style = self.current().style.clone();
        let mut preformatted = self.current().preformatted;
        match name.as_str() {
            "b" | "strong" | "th" => style.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" | "address" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "strike" | "del" => style.strikethrough = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(name.as_bytes()[1] - b'1');
                style.bold = true;
                style.size *= HEADING_SCALES[level];
            }
            "big" => style.size *= BIGGER_SCALE,
            "small" => style.size /= BIGGER_SCALE,
            "center" => style.alignment = Some(ALIGN_CENTER),
            "tt" | "code" | "kbd" | "samp" => style.family = Some("monospace".into()),
            "pre" => {
                style.family = Some("monospace".into());
                preformatted = true;
            }
            "a" => {
                if let Some(target) = attribute("href") {
                    style.link = Some(decode_references(target));
                    style.underline = true;
                    style.color = Some(LINK_COLOR);
                }
            }
            "font" => {
                if let Some(color) = attribute("color").and_then(parse_color) {
                    style.color = Some(color);
                }
                if let Some(face) = attribute("face").and_then(first_family) {
                    style.family = Some(face);
                }
                if let Some(size) = attribute("size").and_then(font_tag_size) {
                    style.size = size;
                }
            }
            "ul" => self.lists.push(None),
            "ol" => self.lists.push(Some(0)),
            _ => {}
        }
        if let Some(alignment) = attribute("align").and_then(parse_alignment) {
            style.alignment = Some(alignment);
        }
        if let Some(settings) = attribute("style") {
            apply_css(&mut style, settings);
        }
        if name == "li" {
            let marker = match self.lists.last_mut() {
                Some(Some(count)) => {
                    *count += 1;
                    format!("\t{count}.\t")
                }
                _ => "\t\u{2022}\t".to_string(),
            };
            for character in marker.chars() {
                self.push(character, &style);
            }
        }
        self.open.push(Open {
            name,
            style,
            preformatted,
        });
    }

    /// Closes the innermost open element called `name`, and what was left open inside it.
    fn close(&mut self, name: &str) {
        if name == "br" {
            self.start("br".into(), &[]);
            return;
        }
        if matches!(name, "ul" | "ol") {
            self.lists.pop();
        }
        let found = self.open.iter().rposition(|open| open.name == name);
        if is_block(name) {
            self.end_paragraph();
        }
        if let Some(index) = found {
            self.open.truncate(index);
        }
    }

    /// Adds text found between tags, folding white space as a browser does.
    fn text(&mut self, raw: &str) {
        let preformatted = self.current().preformatted;
        let style = self.current().style.clone();
        for character in decode_references(raw).chars() {
            if character == '\r' {
                continue;
            }
            if !preformatted && character.is_ascii_whitespace() {
                self.space.get_or_insert_with(|| style.clone());
                continue;
            }
            if let Some(space_style) = self.space.take() {
                let at_start = self
                    .last_character()
                    .is_none_or(|last| matches!(last, PARAGRAPH_BREAK | LINE_BREAK | '\t'));
                if !at_start {
                    self.push(' ', &space_style);
                }
            }
            self.push(character, &style);
        }
    }

    /// Puts a paragraph break after the text so far, unless there is one or no text.
    fn end_paragraph(&mut self) {
        self.space = None;
        if self.last_character().is_some_and(|last| last != PARAGRAPH_BREAK) {
            let style = self.current().style.clone();
            self.push(PARAGRAPH_BREAK, &style);
        }
    }

    fn push(&mut self, character: char, style: &TextStyle) {
        match self.pieces.last_mut() {
            Some(piece) if piece.style == *style => piece.text.push(character),
            _ => self.pieces.push(Piece {
                text: character.to_string(),
                style: style.clone(),
            }),
        }
    }

    fn last_character(&self) -> Option<char> {
        self.pieces.last().and_then(|piece| piece.text.chars().next_back())
    }

    fn current(&self) -> &Open {
        // `parse` opens the document itself first, and `close` never removes it.
        &self.open[self.open.len() - 1]
    }
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "ul"
            | "ol"
            | "li"
            | "table"
            | "tr"
            | "blockquote"
            | "pre"
            | "center"
            | "address"
    )
}

/// Reads a tag's attributes up to its `>`; gives them (names in lower case) and what follows.
fn read_attributes(mut rest: &str) -> (Vec<(String, String)>, &str) {
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_start_matches(|character: char| character.is_ascii_whitespace() || character == '/');
        if rest.is_empty() {
            return (attributes, rest);
        }
        if let Some(after) = rest.strip_prefix('>') {
            return (attributes, after);
        }
        let name_end = rest
            .char_indices()
            .skip(1)
            .find(|&(_, character)| character.is_ascii_whitespace() || matches!(character, '=' | '>' | '/'))
            .map_or(rest.len(), |(index, _)| index);
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            rest = after.trim_start();
            if let Some(quote) = rest.chars().next().filter(|&first| matches!(first, '"' | '\'')) {
                let quoted = &rest[1..];
                let end = quoted.find(quote).unwrap_or(quoted.len());
                value = quoted[..end].to_string();
                rest = quoted.get(end + 1..).unwrap_or("");
            } else {
                let end = rest
                    .find(|character: char| character.is_ascii_whitespace() || character == '>')
                    .unwrap_or(rest.len());
                value = rest[..end].to_string();
                rest = &rest[end..];
            }
        }
        attributes.push((name, value));
    }
}

/// Applies the settings of a `style="..."` attribute.
fn apply_css(style: &mut TextStyle, settings: &str) {
    for setting in decode_references(settings).split(';') {
        let Some((property, value)) = setting.split_once(':') else {
            continue;
        };
        let value = value.replace("!important", "");
        let value = value.trim();
        let lower = value.to_ascii_lowercase();
        match property.trim().to_ascii_lowercase().as_str() {
            "color" => style.color = parse_color(value).or(style.color),
            "font-size" => style.size = css_size(&lower, style.size).unwrap_or(style.size),
            "font-family" => style.family = first_family(value).or(style.family.take()),
            "font-weight" => {
                style.bold = match lower.parse::<u32>() {
                    Ok(weight) => weight >= 600,
                    Err(_) => matches!(lower.as_str(), "bold" | "bolder"),
                }
            }
            "font-style" => style.italic = matches!(lower.as_str(), "italic" | "oblique"),
            "text-decoration" => {
                style.underline = lower.contains("underline");
                style.strikethrough = lower.contains("line-through");
            }
            "text-align" => style.alignment = parse_alignment(value).or(style.alignment),
            _ => {}
        }
    }
}

/// A CSS `font-size` in points (a CSS pixel is one point in iOS's importer).
fn css_size(value: &str, around: f64) -> Option<f64> {
    let named = [
        ("xx-small", 9.0),
        ("x-small", 10.0),
        ("small", 13.0),
        ("medium", 16.0),
        ("large", 18.0),
        ("x-large", 24.0),
        ("xx-large", 32.0),
    ];
    if let Some(&(_, size)) = named.iter().find(|(name, _)| *name == value) {
        return Some(size);
    }
    let digits_end = value
        .find(|character: char| !character.is_ascii_digit() && character != '.')
        .unwrap_or(value.len());
    let number: f64 = value[..digits_end].parse().ok()?;
    match value[digits_end..].trim() {
        "" | "px" | "pt" => Some(number),
        "em" | "rem" => Some(number * around),
        "%" => Some(number * around / PERCENT),
        _ => None,
    }
}

/// The size a `<font size="...">` asks for: 1 to 7, or `+n` and `-n` from 3.
fn font_tag_size(value: &str) -> Option<f64> {
    let value = value.trim();
    let number: i64 = value.trim_start_matches('+').parse().ok()?;
    let step = if value.starts_with(['+', '-']) {
        FONT_TAG_BASE.saturating_add(number)
    } else {
        number
    };
    let index = step.clamp(1, FONT_TAG_SIZES.len() as i64) - 1;
    Some(FONT_TAG_SIZES[index as usize])
}

/// The first family of a CSS list, without its quotes.
fn first_family(list: &str) -> Option<String> {
    let first = list.split(',').next()?.trim().trim_matches(['"', '\'']).trim();
    (!first.is_empty()).then(|| first.to_string())
}

fn parse_alignment(value: &str) -> Option<isize> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" => Some(ALIGN_LEFT),
        "center" => Some(ALIGN_CENTER),
        "right" => Some(ALIGN_RIGHT),
        "justify" => Some(ALIGN_JUSTIFIED),
        _ => None,
    }
}

/// A CSS colour: a name, `#rgb`, `#rrggbb`, `rrggbb`, `rgb(...)` or `rgba(...)`.
fn parse_color(value: &str) -> Option<[f64; 4]> {
    let value = value.trim().to_ascii_lowercase();
    if value == "transparent" {
        return Some([0.0; 4]);
    }
    let named: [(&str, u32); 20] = [
        ("black", 0x000000),
        ("white", 0xffffff),
        ("red", 0xff0000),
        ("green", 0x008000),
        ("blue", 0x0000ff),
        ("yellow", 0xffff00),
        ("gray", 0x808080),
        ("grey", 0x808080),
        ("silver", 0xc0c0c0),
        ("maroon", 0x800000),
        ("olive", 0x808000),
        ("lime", 0x00ff00),
        ("aqua", 0x00ffff),
        ("cyan", 0x00ffff),
        ("teal", 0x008080),
        ("navy", 0x000080),
        ("fuchsia", 0xff00ff),
        ("magenta", 0xff00ff),
        ("purple", 0x800080),
        ("orange", 0xffa500),
    ];
    let channel = |number: u32| f64::from(number & 0xff) / 255.0;
    let packed = |rgb: u32| [channel(rgb >> 16), channel(rgb >> 8), channel(rgb), 1.0];
    if let Some(&(_, rgb)) = named.iter().find(|(name, _)| *name == value) {
        return Some(packed(rgb));
    }
    if let Some(list) = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb(")) {
        let numbers: Vec<f64> = list
            .trim_end_matches(')')
            .split(',')
            .filter_map(|number| number.trim().parse().ok())
            .collect();
        let part = |index: usize| (numbers[index] / 255.0).clamp(0.0, 1.0);
        return match numbers.len() {
            3 => Some([part(0), part(1), part(2), 1.0]),
            4 => Some([part(0), part(1), part(2), numbers[3].clamp(0.0, 1.0)]),
            _ => None,
        };
    }
    let hex = value.strip_prefix('#').unwrap_or(&value);
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        // `#abc` stands for `#aabbcc`.
        3 => Some(packed(
            ((number & 0xf00) * 0x1100) | ((number & 0x0f0) * 0x110) | ((number & 0x00f) * 0x11),
        )),
        6 => Some(packed(number)),
        _ => None,
    }
}

/// Replaces `&amp;`, `&#38;` and the like by their characters; unknown ones stay as written.
fn decode_references(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        let found = rest
            .bytes()
            .take(LONGEST_REFERENCE + 2)
            .position(|byte| byte == b';')
            .and_then(|end| reference(&rest[1..end]).map(|character| (character, end)));
        match found {
            Some((character, end)) => {
                output.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                output.push('&');
                rest = &rest[1..];
            }
        }
    }
    output.push_str(rest);
    output
}

/// The character named between `&` and `;`.
fn reference(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        // Browsers read 128 to 159 as Windows-1252 letters, not as control codes.
        let code = match code {
            0x80..=0x9F => match WINDOWS_LATIN1_HIGH[(code - 0x80) as usize] {
                0 => code,
                mapped => u32::from(mapped),
            },
            _ => code,
        };
        return char::from_u32(code);
    }
    let named = [
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
        ("apos", '\''),
        ("nbsp", '\u{a0}'),
        ("copy", '\u{a9}'),
        ("reg", '\u{ae}'),
        ("trade", '\u{2122}'),
        ("hellip", '\u{2026}'),
        ("mdash", '\u{2014}'),
        ("ndash", '\u{2013}'),
        ("lsquo", '\u{2018}'),
        ("rsquo", '\u{2019}'),
        ("ldquo", '\u{201c}'),
        ("rdquo", '\u{201d}'),
        ("laquo", '\u{ab}'),
        ("raquo", '\u{bb}'),
        ("bull", '\u{2022}'),
        ("middot", '\u{b7}'),
        ("deg", '\u{b0}'),
        ("plusmn", '\u{b1}'),
        ("times", '\u{d7}'),
        ("divide", '\u{f7}'),
        ("cent", '\u{a2}'),
        ("pound", '\u{a3}'),
        ("yen", '\u{a5}'),
        ("euro", '\u{20ac}'),
    ];
    named
        .iter()
        .find(|(known, _)| *known == name)
        .map(|&(_, character)| character)
}

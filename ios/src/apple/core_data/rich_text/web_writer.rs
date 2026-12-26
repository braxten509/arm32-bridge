//! Writes a document as a web page, the way Apple's own programs do.
//!
//! Used by `crate::apple::core_data::attributed_documents`.
//! Uses `super::{facts, writer}` and the families and heights of fonts.
//!
//! Main parts, in order: `write`, the page's head, the styles of paragraphs, the styles of letters, and the body.

use super::facts::{find, wall_clock};
use super::writer::{marker_end, split_paragraphs};
use super::{Color, Document, Fact, ListLevel, Look, Paragraph};
use crate::apple::graphics::drawing::{family_of, font_measures};

const FULL_BYTE: f64 = 255.0;
const PERCENT: f64 = 100.0;
const NO_BREAK_SPACE: char = '\u{A0}';
/// What the page's head calls each fact.
const HEAD_NAMES: [(&str, &str); 9] = [
    ("NSSubjectDocumentAttribute", "Subject"),
    ("NSAuthorDocumentAttribute", "Author"),
    ("NSCompanyDocumentAttribute", "Company"),
    ("NSCopyrightDocumentAttribute", "Copyright"),
    ("NSEditorDocumentAttribute", "LastAuthor"),
    ("NSCommentDocumentAttribute", "Description"),
    ("NSKeywordsDocumentAttribute", "Keywords"),
    ("NSCreationTimeDocumentAttribute", "CreationTime"),
    ("NSModificationTimeDocumentAttribute", "ModificationTime"),
];

/// The page. The first text is written in a font only where the program chose one.
pub(in crate::apple::core_data) fn write(document: &Document) -> String {
    let mut page = Page::default();
    let mut open_lists: Vec<ListLevel> = Vec::new();
    for (paragraph, segments) in split_paragraphs(document) {
        let lists = paragraph.as_ref().map_or(&[][..], |paragraph| &paragraph.lists);
        page.change_lists(&mut open_lists, lists);
        page.paragraph(paragraph.as_ref(), &segments);
    }
    page.change_lists(&mut open_lists, &[]);
    head(document, &page) + &page.body + "</body>\n</html>\n"
}

fn head(document: &Document, page: &Page) -> String {
    let facts = &document.facts;
    let title = match find(facts, "NSTitleDocumentAttribute") {
        Some(Fact::Words(title)) => escaped(title),
        _ => String::new(),
    };
    let mut all = format!(
        "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"http://www.w3.org/TR/html4/strict.dtd\">\n<html>\n<head>\n\
         <meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\">\n\
         <meta http-equiv=\"Content-Style-Type\" content=\"text/css\">\n<title>{title}</title>\n"
    );
    for (name, shown) in HEAD_NAMES {
        let value = match find(facts, name) {
            Some(Fact::Words(text)) => escaped(text),
            Some(Fact::WordList(words)) => escaped(&words.join(", ")),
            Some(Fact::Moment(seconds)) => {
                let [year, month, day, hour, minute, second] = wall_clock(*seconds);
                format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
            }
            _ => continue,
        };
        all.push_str(&format!("<meta name=\"{shown}\" content=\"{value}\">\n"));
    }
    all.push_str("<meta name=\"Generator\" content=\"Cocoa HTML Writer\">\n<style type=\"text/css\">\n");
    if let Some(Fact::Color(color)) = find(facts, "BackgroundColor") {
        all.push_str(&format!("body {{background-color: {}}}\n", hexadecimal(*color)));
    }
    for (tag, letter, styles) in [
        ("p", "p", &page.paragraph_styles),
        ("li", "li", &page.item_styles),
        ("span", "s", &page.letter_styles),
        ("ol", "ol", &page.counting_styles),
        ("ul", "ul", &page.bullet_styles),
    ] {
        for (index, style) in styles.iter().enumerate() {
            all.push_str(&format!("{tag}.{letter}{} {{{style}}}\n", index + 1));
        }
        if tag == "span" && page.has_tabs {
            all.push_str("span.Apple-tab-span {white-space:pre}\n");
        }
    }
    all + "</style>\n</head>\n<body>\n"
}

#[derive(Default)]
struct Page {
    body: String,
    paragraph_styles: Vec<String>,
    item_styles: Vec<String>,
    letter_styles: Vec<String>,
    counting_styles: Vec<String>,
    bullet_styles: Vec<String>,
    has_tabs: bool,
}

/// The number of a style, counted from 1.
fn number_of(styles: &mut Vec<String>, style: String) -> usize {
    let known = styles.iter().position(|known| *known == style);
    1 + known.unwrap_or_else(|| {
        styles.push(style);
        styles.len() - 1
    })
}

fn hexadecimal(color: Color) -> String {
    let [red, green, blue, _] = color.map(byte);
    format!("#{red:02x}{green:02x}{blue:02x}")
}

fn byte(part: f64) -> u8 {
    (part.clamp(0.0, 1.0) * FULL_BYTE).round() as u8
}

/// A color, said twice when it is see-through: old readers only know the first way.
fn color_style(name: &str, color: Color) -> String {
    let plain = format!("{name}: {}", hexadecimal(color));
    match color[3] {
        1.0 => plain,
        opacity => {
            let [red, green, blue, _] = color.map(byte);
            format!("{plain}; {name}: rgba({red}, {green}, {blue}, {opacity})")
        }
    }
}

fn paragraph_style(paragraph: Option<&Paragraph>, first: Option<&Look>, is_empty: bool) -> String {
    let usual = Paragraph::default();
    let paragraph = paragraph.unwrap_or(&usual);
    // The list itself sets its items in.
    let (first_indent, indent) = match paragraph.lists.is_empty() {
        true => (paragraph.first_indent, paragraph.indent),
        false => (0.0, 0.0),
    };
    let mut style = format!(
        "margin: {:.1}px {:.1}px {:.1}px {:.1}px",
        paragraph.before,
        (-paragraph.tail).max(0.0),
        paragraph.after,
        indent
    );
    let mut add = |part: String| {
        style.push_str("; ");
        style.push_str(&part);
    };
    if first_indent != indent {
        add(format!("text-indent: {:.1}px", first_indent - indent));
    }
    match paragraph.alignment {
        1 => add("text-align: center".to_string()),
        2 => add("text-align: right".to_string()),
        3 => add("text-align: justify".to_string()),
        _ => {}
    }
    if paragraph.least_height > 0.0 {
        add(format!("line-height: {:.1}px", paragraph.least_height));
    }
    if paragraph.hyphenation > 0.0 {
        add("-webkit-hyphens: auto".to_string());
    }
    if let Some(look) = first {
        if let Some(font) = &look.font {
            let family = match font.starts_with('.') {
                true => ".AppleSystemUIFont",
                false => family_of(font).unwrap_or(font),
            };
            let quoted = match family.contains([' ', '.']) {
                true => format!("'{family}'"),
                false => family.to_string(),
            };
            add(format!("font: {:.1}px {quoted}", look.size));
        }
        if let Some(color) = look.color {
            add(color_style("color", color));
        }
        if let Some(color) = look.stroke_color {
            add(format!("-webkit-text-stroke: {}", hexadecimal(color)));
        }
        if is_empty {
            let own = font_measures(look.font.as_deref().unwrap_or(super::DEFAULT_FONT));
            add(format!(
                "min-height: {:.1}px",
                ((own.ascender + own.descender) * look.size).ceil()
            ));
        }
    }
    style
}

/// Apple names these fonts by their family, and all others by their full name.
fn css_name(name: &str) -> &str {
    match name {
        "Helvetica-Bold" => "Helvetica",
        "ArialMT" | "Arial-BoldMT" => "Arial",
        _ => name,
    }
}

fn letter_style(look: &Look, first: &Look) -> String {
    let name = look.font.as_deref().unwrap_or(super::DEFAULT_FONT);
    let (bold, italic) = super::attributes::traits_of(name);
    let mut style = format!(
        "font-family: '{}'; font-weight: {}; font-style: {}; font-size: {:.2}px",
        css_name(name),
        if bold { "bold" } else { "normal" },
        if italic { "italic" } else { "normal" },
        look.size
    );
    let mut add = |part: String| {
        style.push_str("; ");
        style.push_str(&part);
    };
    if look.stroke_width > 0.0 {
        add("color: rgba(0, 0, 0, 0)".to_string());
    } else if look.color != first.color {
        add(color_style("color", look.color.unwrap_or([0.0, 0.0, 0.0, 1.0])));
    }
    if let Some(color) = look.background {
        add(color_style("background-color", color));
    }
    match (look.underline != 0, look.strike != 0) {
        (true, true) => add("text-decoration: underline line-through".to_string()),
        (true, false) => add("text-decoration: underline".to_string()),
        (false, true) => add("text-decoration: line-through".to_string()),
        (false, false) => {}
    }
    if look.rise != 0.0 {
        add(format!("vertical-align: {:.1}px", look.rise));
    }
    if let Some(kern) = look.kern.filter(|&kern| kern != 0.0) {
        add(format!("letter-spacing: {kern:.1}px"));
    }
    let stroke = look.stroke_color.map_or("#000000".to_string(), hexadecimal);
    if look.stroke_width > 0.0 {
        let width = look.stroke_width / PERCENT * look.size;
        add(format!("-webkit-text-stroke: {width:.2}px {stroke}"));
    } else if first.stroke_color.is_some() && look.stroke_color.is_none() {
        add("-webkit-text-stroke: 0px #000000".to_string());
    }
    match look.ligature {
        Some(0) => add("font-variant-ligatures: no-common-ligatures".to_string()),
        Some(2) => add("font-variant-ligatures: common-ligatures".to_string()),
        _ => {}
    }
    if let Some(shadow) = &look.shadow {
        let [red, green, blue, opacity] = shadow.color.unwrap_or([0.0, 0.0, 0.0, 1.0]);
        // Apple mixes a see-through shadow's color with white as well.
        let [red, green, blue] = [red, green, blue].map(|part| byte(part * opacity + 1.0 - opacity));
        add(format!(
            "text-shadow: {:.1}px {:.1}px {:.1}px rgba({red}, {green}, {blue}, {opacity})",
            shadow.across, shadow.down, shadow.blur
        ));
    }
    if look.kern == Some(0.0) {
        add("font-kerning: none".to_string());
    }
    if let Some(direction) = look.directions.last() {
        let side = if direction % 2 == 1 { "rtl" } else { "ltr" };
        let way = if *direction >= 2 { "bidi-override" } else { "embed" };
        add(format!("direction: {side}; unicode-bidi: {way}"));
    }
    style
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Page {
    /// Closes and opens lists until those of the next paragraph are open.
    fn change_lists(&mut self, open: &mut Vec<ListLevel>, wanted: &[ListLevel]) {
        let same = open
            .iter()
            .zip(wanted)
            .take_while(|(left, right)| left == right)
            .count();
        for level in open.drain(same..).rev() {
            let tag = if counting_kind(&level.marker).is_some() {
                "ol"
            } else {
                "ul"
            };
            self.body.push_str(&format!("</{tag}>\n"));
        }
        for level in &wanted[same..] {
            let (tag, styles, kind) = match counting_kind(&level.marker) {
                Some(kind) => ("ol", &mut self.counting_styles, kind),
                None => ("ul", &mut self.bullet_styles, bullet_kind(&level.marker)),
            };
            let number = number_of(styles, format!("list-style-type: {kind}"));
            self.body.push_str(&format!("<{tag} class=\"{tag}{number}\">\n"));
            open.push(level.clone());
        }
    }

    fn paragraph(&mut self, paragraph: Option<&Paragraph>, segments: &[(String, &Look)]) {
        let Some((_, first)) = segments.first() else { return };
        let is_empty = segments.iter().all(|(text, _)| text.trim_end_matches('\n').is_empty());
        let style = paragraph_style(paragraph, Some(first), is_empty);
        let is_item = paragraph.is_some_and(|paragraph| !paragraph.lists.is_empty());
        let (tag, letter, number) = match is_item {
            true => ("li", "li", number_of(&mut self.item_styles, style)),
            false => ("p", "p", number_of(&mut self.paragraph_styles, style)),
        };
        let side = match paragraph.is_some_and(|paragraph| paragraph.direction == 1) {
            true => " dir=\"rtl\"",
            false => "",
        };
        self.body.push_str(&format!("<{tag}{side} class=\"{letter}{number}\">"));
        self.segments(segments, first, is_item, is_empty);
        self.body.push_str(&format!("</{tag}>\n"));
    }

    fn segments(&mut self, segments: &[(String, &Look)], first: &Look, is_item: bool, is_empty: bool) {
        let mut outer: Option<usize> = None;
        // Inside a link: its address and the style opened within it.
        let mut link: Option<(&String, Option<usize>)> = None;
        for (index, (text, look)) in segments.iter().enumerate() {
            let text = text.trim_end_matches('\n');
            if text.is_empty() && !is_empty {
                continue;
            }
            let marker = (index == 0 && is_item).then(|| marker_end(text)).flatten();
            let text = &text[marker.unwrap_or(0)..];
            let style = number_of(&mut self.letter_styles, letter_style(look, first));
            if let Some((target, inner)) = link {
                if look.link.as_ref() != Some(target) {
                    self.body.push_str(if inner.is_some() { "</span></a>" } else { "</a>" });
                    link = None;
                }
            }
            match (&mut link, &look.link) {
                (Some((_, inner)), _) => {
                    if inner.unwrap_or(outer.unwrap_or(0)) != style {
                        if inner.is_some() {
                            self.body.push_str("</span>");
                        }
                        self.body.push_str(&format!("<span class=\"s{style}\">"));
                        *inner = Some(style);
                    }
                }
                (None, target) => {
                    let must_open = outer != Some(style);
                    if must_open && !(outer.is_some() && target.is_some()) {
                        if outer.is_some() {
                            self.body.push_str("</span>");
                        }
                        self.body.push_str(&format!("<span class=\"s{style}\">"));
                        outer = Some(style);
                    }
                    if let Some(target) = target {
                        self.body.push_str(&format!("<a href=\"{}\">", escaped(target)));
                        let differs = outer != Some(style);
                        if differs {
                            self.body.push_str(&format!("<span class=\"s{style}\">"));
                        }
                        link = Some((target, differs.then_some(style)));
                    }
                }
            }
            self.letters(text, look);
        }
        if let Some((_, inner)) = link {
            self.body.push_str(if inner.is_some() { "</span></a>" } else { "</a>" });
        }
        self.body.push_str(if is_empty { "</span><br>" } else { "</span>" });
    }

    fn letters(&mut self, text: &str, look: &Look) {
        let raised = match look.raised.signum() {
            1 => Some("sup"),
            -1 => Some("sub"),
            _ => None,
        };
        if let Some(tag) = raised {
            self.body.push_str(&format!("<{tag}>"));
        }
        let mut letters = text.chars().peekable();
        while let Some(letter) = letters.next() {
            match letter {
                ' ' if letters.peek() == Some(&' ') => {
                    // Pages show rows of spaces as one, unless all but the last cannot break.
                    let mut row = String::new();
                    while letters.next_if_eq(&' ').is_some() {
                        row.push(NO_BREAK_SPACE);
                    }
                    self.body
                        .push_str(&format!("<span class=\"Apple-converted-space\">{row} </span>"));
                }
                '\t' => {
                    let mut row = "\t".to_string();
                    while letters.next_if_eq(&'\t').is_some() {
                        row.push('\t');
                    }
                    self.has_tabs = true;
                    self.body
                        .push_str(&format!("<span class=\"Apple-tab-span\">{row}</span>"));
                }
                '\u{2028}' => self.body.push_str("<br>\n"),
                '\u{C}' => {}
                '\u{FFFC}' => {
                    if let Some(name) = &look.attachment {
                        let name = escaped(name);
                        self.body
                            .push_str(&format!("<img src=\"file:///{name}\" alt=\"{name}\">"));
                    }
                }
                _ => self.body.push_str(&escaped(letter.encode_utf8(&mut [0; 4]))),
            }
        }
        if let Some(tag) = raised {
            self.body.push_str(&format!("</{tag}>"));
        }
    }
}

/// How a web page calls a way to count; nothing for bullets.
fn counting_kind(marker: &str) -> Option<&'static str> {
    [
        ("{decimal}", "decimal"),
        ("{lower-alpha}", "lower-alpha"),
        ("{upper-alpha}", "upper-alpha"),
        ("{lower-latin}", "lower-latin"),
        ("{upper-latin}", "upper-latin"),
        ("{lower-roman}", "lower-roman"),
        ("{upper-roman}", "upper-roman"),
        ("{lower-greek}", "lower-greek"),
        ("{lower-hexadecimal}", "lower-hexadecimal"),
        ("{upper-hexadecimal}", "upper-hexadecimal"),
        ("{octal}", "octal"),
    ]
    .iter()
    .find(|(name, _)| marker.contains(name))
    .map(|&(_, kind)| kind)
}

fn bullet_kind(marker: &str) -> &'static str {
    ["circle", "square", "hyphen", "box", "check", "diamond"]
        .into_iter()
        .find(|name| marker.contains(name))
        .unwrap_or("disc")
}

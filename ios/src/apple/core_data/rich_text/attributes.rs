//! Turns looks into Apple's attributes, and attributes back into looks.
//!
//! Used by `crate::apple::core_data::attributed_documents`.
//! Uses `crate::apple::core_data::{collections, paragraphs, string}`, the colors and fonts of `graphics` and the
//! fonts and shadows of `screens::controls`.
//!
//! Main parts, in order: fonts, `attributes_of` with its paragraph, and `look_of` with its paragraph.

use super::{Color, ListLevel, Look, Paragraph, Shadow, Tab, DEFAULT_FONT, DEFAULT_SIZE};
use crate::apple::core_data::paragraphs::{list, style, tab};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    apple_face, face_with_traits, families, family_of, make_color, names_in, rgba_if_color, BOLD_TRAIT, ITALIC_TRAIT,
};
use crate::apple::screens::controls;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The traits a system font is asked for by.
/// Apple has this older Japanese font without listing it.
const HIDDEN_FAMILY: &str = "HiraKakuProN-";

pub(in crate::apple::core_data) type Pairs = Vec<(String, Id)>;

/// Whether a font of this name is bold, and whether it is slanted.
pub(super) fn traits_of(name: &str) -> (bool, bool) {
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    (has(&["Bold", "bold", "Heavy", "Black"]), has(&["Italic", "Oblique"]))
}

/// The full name of the font that a file calls `name`.
fn full_name(name: &str, bold: bool, italic: bool) -> String {
    let known = |name: &str| family_of(name).is_some() || name.starts_with('.') || name.starts_with(HIDDEN_FAMILY);
    let has_all = |found: (bool, bool)| (found.0 || !bold) && (found.1 || !italic);
    let families = families();
    if known(name) && has_all(traits_of(name)) && !(families.contains(&name) && (bold || italic)) {
        return name.to_string();
    }
    let family = families
        .iter()
        .copied()
        .find(|family| family.eq_ignore_ascii_case(name))
        .or_else(|| family_of(name));
    if family.is_none() {
        // Perhaps a font the game brought along; else the usual one.
        let own = runtime::send(
            runtime::class_named("UIFont"),
            "fontNamesForFamilyName:",
            &[string::hand_out(name)],
        );
        if let Some(&first) = collections::array_items(own).first() {
            return string::get(first);
        }
    }
    // The face of the family with these traits, as `UIFont` picks it.
    let traits = if bold { BOLD_TRAIT } else { 0 } | if italic { ITALIC_TRAIT } else { 0 };
    let plain = apple_face(family.unwrap_or(DEFAULT_FONT));
    if let Some(face) = plain.and_then(|plain| face_with_traits(plain, traits)) {
        return face.to_string();
    }
    let faces = names_in(family.unwrap_or(DEFAULT_FONT));
    let fitting = faces.iter().filter(|face| traits_of(face) == (bold, italic));
    // The plainest face has the shortest name: "Helvetica" rather than "Helvetica-Light".
    fitting
        .min_by_key(|face| face.len())
        .or(faces.first())
        .map_or(DEFAULT_FONT, |face| face)
        .to_string()
}

fn font(look: &Look) -> Option<Id> {
    let name = look.font.as_deref()?;
    let traits = (if look.bold { BOLD_TRAIT } else { 0 } | if look.italic { ITALIC_TRAIT } else { 0 }) as isize;
    if name.starts_with('.') && traits != 0 && traits_of(name) != (look.bold, look.italic) {
        return Some(controls::system_font(traits, look.size));
    }
    Some(controls::font(&full_name(name, look.bold, look.italic), look.size))
}

/// The attributes of a look, in the order of their names. New objects go to `made`, to be released later.
pub(in crate::apple::core_data) fn attributes_of(
    look: &Look,
    paragraph: Option<Id>,
    attachment: Option<Id>,
    made: &mut Vec<Id>,
) -> Pairs {
    let mut pairs: Pairs = Vec::new();
    if let Some(font) = font(look) {
        pairs.push(("NSFont".to_string(), font));
    }
    let mut add = |key: &str, value: Id| {
        made.push(value);
        pairs.push((key.to_string(), value));
    };
    for (key, color) in [
        ("NSColor", look.color),
        ("NSBackgroundColor", look.background),
        ("NSUnderlineColor", look.underline_color),
        ("NSStrikethroughColor", look.strike_color),
        ("NSStrokeColor", look.stroke_color),
    ] {
        if let Some(color) = color {
            add(key, make_color(color));
        }
    }
    for (key, value) in [
        ("NSUnderline", Some(look.underline).filter(|&line| line != 0)),
        ("NSStrikethrough", Some(look.strike).filter(|&line| line != 0)),
        ("NSSuperScript", Some(look.raised).filter(|&raised| raised != 0)),
        ("NSLigature", look.ligature),
    ] {
        if let Some(value) = value {
            add(key, collections::number_int(value));
        }
    }
    for (key, value) in [
        ("NSBaselineOffset", Some(look.rise).filter(|&value| value != 0.0)),
        ("NSStrokeWidth", Some(look.stroke_width).filter(|&value| value != 0.0)),
        ("NSObliqueness", Some(look.slant).filter(|&value| value != 0.0)),
        ("NSExpansion", Some(look.expansion).filter(|&value| value != 0.0)),
        ("NSKern", look.kern),
    ] {
        if let Some(value) = value {
            add(key, collections::number_float(value));
        }
    }
    if let Some(shadow) = &look.shadow {
        let color = shadow.color.map(make_color);
        add(
            "NSShadow",
            controls::make_shadow([shadow.across, shadow.down], shadow.blur, color),
        );
        color.into_iter().for_each(counted::release);
    }
    if !look.directions.is_empty() {
        let numbers: Vec<Id> = look
            .directions
            .iter()
            .map(|&value| collections::number_int(value))
            .collect();
        add("NSWritingDirection", collections::array_from(&numbers));
        numbers.into_iter().for_each(counted::release);
    }
    if let Some(target) = &look.link {
        let class = runtime::class_named("NSURL");
        let address = runtime::send(class, "URLWithString:", &[string::hand_out(target)]);
        let link = if address == 0 {
            string::hand_out(target)
        } else {
            address
        };
        pairs.push(("NSLink".to_string(), link));
    }
    pairs.extend(paragraph.map(|style| ("NSParagraphStyle".to_string(), style)));
    pairs.extend(attachment.map(|file| ("NSAttachment".to_string(), file)));
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

/// A new `NSParagraphStyle`.
pub(in crate::apple::core_data) fn style_of(paragraph: &Paragraph) -> Id {
    let empty = runtime::send(runtime::class_named("NSMutableParagraphStyle"), "alloc", &[]);
    let object = runtime::send(empty, "init", &[]);
    runtime::send(object, "setAlignment:", &[paragraph.alignment as usize]);
    runtime::send(object, "setBaseWritingDirection:", &[paragraph.direction as usize]);
    for (name, value) in measures(paragraph) {
        if value != 0.0 {
            style::set_number(object, name, value);
        }
    }
    if let Some(tabs) = &paragraph.tabs {
        let tabs: Vec<Id> = tabs
            .iter()
            .map(|tab| tab::make(tab.alignment as isize, tab.place, 0))
            .collect();
        let all = collections::array_from(&tabs);
        style::set_tab_stops(object, 0, all);
        tabs.into_iter().chain([all]).for_each(counted::release);
    }
    if !paragraph.lists.is_empty() {
        let lists: Vec<Id> = paragraph
            .lists
            .iter()
            .map(|level| list::make(&level.marker, level.start))
            .collect();
        let all = collections::array_from(&lists);
        runtime::send(object, "setTextLists:", &[all]);
        lists.into_iter().chain([all]).for_each(counted::release);
    }
    let fixed = runtime::send(object, "copy", &[]);
    counted::release(object);
    fixed
}

fn measures(paragraph: &Paragraph) -> [(&'static str, f64); 11] {
    [
        ("firstLineHeadIndent", paragraph.first_indent),
        ("headIndent", paragraph.indent),
        ("tailIndent", paragraph.tail),
        ("paragraphSpacingBefore", paragraph.before),
        ("paragraphSpacing", paragraph.after),
        ("lineSpacing", paragraph.line_spacing),
        ("minimumLineHeight", paragraph.least_height),
        ("maximumLineHeight", paragraph.most_height),
        ("lineHeightMultiple", paragraph.height_multiple),
        ("hyphenationFactor", paragraph.hyphenation),
        ("defaultTabInterval", paragraph.tab_interval),
    ]
}

/// What attributes look like; text without a font is written in the usual one.
pub(in crate::apple::core_data) fn look_of(pairs: &[(String, Id)]) -> Look {
    let find = |key: &str| pairs.iter().find(|(name, _)| name == key).map(|&(_, value)| value);
    let color = |key: &str| -> Option<Color> { find(key).and_then(rgba_if_color) };
    let whole = |key: &str| find(key).map(collections::number_as_i64);
    let real = |key: &str| find(key).map(collections::number_as_f64);
    let (font, size) = match find("NSFont").map(controls::font_name_and_size) {
        Some((name, size)) => (Some(name), size),
        None => (None, DEFAULT_SIZE),
    };
    let (bold, italic) = traits_of(font.as_deref().unwrap_or(DEFAULT_FONT));
    Look {
        font,
        size,
        bold,
        italic,
        color: color("NSColor"),
        background: color("NSBackgroundColor"),
        underline: whole("NSUnderline").unwrap_or(0),
        underline_color: color("NSUnderlineColor"),
        strike: whole("NSStrikethrough").unwrap_or(0),
        strike_color: color("NSStrikethroughColor"),
        rise: real("NSBaselineOffset").unwrap_or(0.0),
        raised: whole("NSSuperScript").unwrap_or(0),
        kern: real("NSKern"),
        ligature: whole("NSLigature"),
        stroke_width: real("NSStrokeWidth").unwrap_or(0.0),
        stroke_color: color("NSStrokeColor"),
        slant: real("NSObliqueness").unwrap_or(0.0),
        expansion: real("NSExpansion").unwrap_or(0.0),
        shadow: find("NSShadow").map(|object| {
            let ([across, down], blur, color) = controls::shadow_parts(object);
            Shadow {
                across,
                down,
                blur,
                color: rgba_if_color(color),
            }
        }),
        link: find("NSLink").map(|link| match string::is_string(link) {
            true => string::get(link),
            false => string::get(runtime::send(link, "absoluteString", &[])),
        }),
        directions: find("NSWritingDirection").map_or(Vec::new(), |list| {
            let numbers = collections::array_items(list).into_iter();
            numbers.map(collections::number_as_i64).collect()
        }),
        attachment: None,
    }
}

/// How a paragraph style sets its paragraph.
pub(in crate::apple::core_data) fn paragraph_of(object: Id) -> Paragraph {
    let number = |name| style::number(object, name);
    let tabs = collections::array_items(style::tab_stops(object, 0))
        .into_iter()
        .map(|item| Tab {
            alignment: tab::alignment(item, 0) as i64,
            place: tab::location(item, 0),
            decimal: false,
        });
    let lists = runtime::send(object, "textLists", &[]);
    Paragraph {
        alignment: style::word(object, "alignment") as i64,
        first_indent: number("firstLineHeadIndent"),
        indent: number("headIndent"),
        tail: number("tailIndent"),
        before: number("paragraphSpacingBefore"),
        after: number("paragraphSpacing"),
        line_spacing: number("lineSpacing"),
        least_height: number("minimumLineHeight"),
        most_height: number("maximumLineHeight"),
        height_multiple: number("lineHeightMultiple"),
        hyphenation: number("hyphenationFactor"),
        direction: style::word(object, "baseWritingDirection") as i64,
        tabs: Some(tabs.collect()),
        tab_interval: number("defaultTabInterval"),
        lists: collections::array_items(lists)
            .into_iter()
            .map(|item| ListLevel {
                marker: list::format_of(item),
                start: list::start(item, 0) as i64,
            })
            .collect(),
    }
}

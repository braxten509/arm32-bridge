//! Writes the start of a Rich Text file: its fonts, its colors and what is known about the document.
//!
//! Used by `super::writer`.
//! Uses `super::writer::escaped` and the time zone through `super::facts::wall_clock`.
//!
//! Main parts, in order: `text_width`, `write`, the tables, facts for readers, the page, and its background.

use super::facts::{find, number, wall_clock};
use super::writer::{escaped, whole};
use super::{Color, Fact, TWIPS};

/// The version of Apple's writer whose form this is.
const WRITER_VERSION: &str = "2822";
const FULL_BYTE: f64 = 255.0;
const FULL_EXACT: f64 = 100_000.0;
const PERCENT: f64 = 100.0;
const FONTS_PER_LINE: usize = 3;
const COLORS_PER_LINE: usize = 4;
/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;
/// Facts for readers, in the order they are written; those with a star are Apple's own additions.
const ABOUT: [(&str, &str); 12] = [
    ("NSTitleDocumentAttribute", "title"),
    ("NSSubjectDocumentAttribute", "subject"),
    ("NSAuthorDocumentAttribute", "author"),
    ("NSCompanyDocumentAttribute", "*\\company"),
    ("NSCopyrightDocumentAttribute", "*\\copyright"),
    ("NSManagerDocumentAttribute", "manager"),
    ("NSCategoryDocumentAttribute", "category"),
    ("NSCommentDocumentAttribute", "doccomm"),
    ("NSEditorDocumentAttribute", "operator"),
    ("NSCreationTimeDocumentAttribute", "creatim"),
    ("NSModificationTimeDocumentAttribute", "revtim"),
    ("NSKeywordsDocumentAttribute", "keywords"),
];

pub(super) type Facts = [(&'static str, Fact)];

/// Top, left, bottom and right margins.
fn margins(facts: &Facts) -> [f64; 4] {
    let mut all = match find(facts, "PaperMargin") {
        Some(Fact::Edges(edges)) => *edges,
        _ => [72.0, 90.0, 72.0, 90.0],
    };
    for (index, name) in ["TopMargin", "LeftMargin", "BottomMargin", "RightMargin"]
        .into_iter()
        .enumerate()
    {
        all[index] = number(facts, name).unwrap_or(all[index]);
    }
    all
}

/// How wide lines are on the document's paper.
pub(super) fn text_width(facts: &Facts) -> f64 {
    let [_, left, _, right] = margins(facts);
    let paper = match find(facts, "PaperSize") {
        Some(Fact::Size(width, _)) => *width,
        _ => 612.0,
    };
    paper - left - right
}

/// Everything before the first paragraph. `lists` is the table of lists, `interval` the first paragraph's own.
pub(super) fn write(facts: &Facts, fonts: &[String], colors: &[Color], lists: &str, interval: f64) -> String {
    let mut all = format!("{{\\rtf1\\ansi\\ansicpg1252\\cocoartf{WRITER_VERSION}\n");
    if let Some(value) = number(facts, "ReadOnly").filter(|&value| value != 0.0) {
        all.push_str(&format!("\\readonlydoc{value}"));
    }
    let scaling = number(facts, "TextScaling").unwrap_or(1.0);
    all.push_str(&format!("\\cocoatextscaling{scaling}\\cocoaplatform1"));
    all.push_str(&font_table(fonts));
    all.push_str(&color_tables(colors));
    all.push_str(lists);
    let page = about(facts) + &page_words(facts);
    if !page.is_empty() {
        all.push_str(&page);
        all.push('\n');
    }
    if let Some(factor) = number(facts, "HyphenationFactor").filter(|&factor| factor != 0.0) {
        all.push_str(&format!("\\hyphauto1\\hyphfactor{}\n", whole(factor * PERCENT)));
    }
    let interval = number(facts, "DefaultTabInterval").or(Some(interval).filter(|&interval| interval != 0.0));
    if let Some(interval) = interval {
        all.push_str(&format!("\\deftab{}\n", whole(interval * TWIPS)));
    }
    if let Some(Fact::Color(color)) = find(facts, "BackgroundColor") {
        all.push_str(&background(*color));
    }
    all
}

fn font_table(fonts: &[String]) -> String {
    let mut all = "{\\fonttbl".to_string();
    for (index, name) in fonts.iter().enumerate() {
        if index > 0 && index % FONTS_PER_LINE == 0 {
            all.push('\n');
        }
        let starts = |words: &[&str]| words.iter().any(|word| name.starts_with(word));
        let family = if starts(&["Helvetica", "Arial"]) {
            "fswiss"
        } else if starts(&["Times"]) {
            "froman"
        } else if name.starts_with("Courier") && !name.starts_with("CourierNew") {
            "fmodern"
        } else {
            "fnil"
        };
        // The number of the Chinese character set, for Apple's Chinese font.
        let set = if starts(&["PingFang"]) { 134 } else { 0 };
        all.push_str(&format!("\\f{index}\\{family}\\fcharset{set} {};", escaped(name)));
    }
    all + "}\n"
}

/// Both color tables: the old one with bytes, and Apple's finer one.
fn color_tables(colors: &[Color]) -> String {
    let mut old = "{\\colortbl;\\red255\\green255\\blue255;".to_string();
    let mut exact = "{\\*\\expandedcolortbl;;".to_string();
    for (index, &[red, green, blue, opacity]) in colors.iter().enumerate() {
        // White is the first color of the first line.
        if (index + 1) % COLORS_PER_LINE == 0 {
            old.push('\n');
            exact.push('\n');
        }
        let byte = |part: f64| whole(part.clamp(0.0, 1.0) * FULL_BYTE);
        old.push_str(&format!(
            "\\red{}\\green{}\\blue{};",
            byte(red),
            byte(green),
            byte(blue)
        ));
        let part = |part: f64| whole(part * FULL_EXACT);
        exact.push_str(&match red == green && green == blue {
            true => format!("\\csgray\\c{}", part(red)),
            false => format!("\\cssrgb\\c{}\\c{}\\c{}", part(red), part(green), part(blue)),
        });
        if opacity != 1.0 {
            exact.push_str(&format!("\\c{}", part(opacity)));
        }
        exact.push(';');
    }
    format!("{old}}}\n{exact}}}\n")
}

/// The title, the author and so on, or nothing.
fn about(facts: &Facts) -> String {
    let mut all = String::new();
    for (name, word) in ABOUT {
        let Some(fact) = find(facts, name) else { continue };
        let value = match fact {
            Fact::Words(text) => format!(" {}", escaped(text)),
            Fact::WordList(words) => format!(" {}", escaped(&words.join(", "))),
            Fact::Moment(seconds) => {
                let [year, month, day, hour, minute, second] = wall_clock(*seconds);
                let exact = whole(*seconds - APPLE_START);
                format!("\\yr{year}\\mo{month}\\dy{day}\\hr{hour}\\min{minute}\\sec{second}\\timesinceref{exact}")
            }
            _ => continue,
        };
        all.push_str(&format!("\n{{\\{word}{value}}}"));
    }
    match all.is_empty() {
        true => all,
        false => format!("{{\\info{all}}}"),
    }
}

/// The size of the paper and of the window.
fn page_words(facts: &Facts) -> String {
    let mut all = String::new();
    let twips = |points: f64| whole(points * TWIPS);
    if let Some(Fact::Size(width, height)) = find(facts, "PaperSize") {
        all.push_str(&format!("\\paperw{}\\paperh{}", twips(*width), twips(*height)));
    }
    let names = ["PaperMargin", "TopMargin", "LeftMargin", "BottomMargin", "RightMargin"];
    if names.iter().any(|name| find(facts, name).is_some()) {
        let [top, left, bottom, right] = margins(facts).map(twips);
        all.push_str(&format!("\\margl{left}\\margr{right}\\margb{bottom}\\margt{top}"));
    }
    if let Some(Fact::Size(width, height)) = find(facts, "ViewSize") {
        all.push_str(&format!("\\vieww{}\\viewh{}", twips(*width), twips(*height)));
    }
    let kind = number(facts, "ViewMode").unwrap_or(0.0);
    if find(facts, "ViewSize").is_some() || kind != 0.0 {
        all.push_str(&format!("\\viewkind{kind}"));
    }
    if let Some(zoom) = number(facts, "ViewZoom") {
        all.push_str(&format!("\\viewscale{}", whole(zoom)));
    }
    all
}

/// The color of the page, told as a rectangle behind everything.
fn background(color: Color) -> String {
    let byte = |part: f64| whole(part.clamp(0.0, 1.0) * FULL_BYTE);
    let [red, green, blue, _] = color;
    let fill = byte(red) | byte(green) << 8 | byte(blue) << 16;
    let facts = [
        ("shapeType", 1),
        ("fFlipH", 0),
        ("fFlipV", 0),
        ("fillColor", fill),
        ("fFilled", 1),
        ("lineWidth", 0),
        ("fLine", 0),
        ("bWMode", 9),
        ("fBackground", 1),
    ];
    let facts: String = facts
        .iter()
        .map(|(name, value)| format!("{{\\sp{{\\sn {name}}}{{\\sv {value}}}}}"))
        .collect();
    format!(
        "{{\\*\\background {{\\shp{{\\*\\shpinst\\shpleft0\\shptop0\\shpright0\\shpbottom0\\shpfhdr0\\shpbxmargin\
         \\shpbymargin\\shpwr0\\shpwrk0\\shpfblwtxt1\\shpz0\\shplid1025{facts}}}}}}}\n"
    )
}

//! Reads an attributed string out of document data: plain text or HTML.
//!
//! Used by `super::attributed`, which calls `register` after making `NSAttributedString`. Uses
//! `super::{html_text, attributed_runs, collections, data, string}`, `screens::controls` (fonts),
//! `graphics::drawing` (colours), `services::extras` (errors), `shared`, `apple_objects::runtime`,
//! and `loader::symbols`.
//!
//! Rich Text (`.rtf`) documents cannot be read here; asking for one gives nil and an `NSError`,
//! as iOS does for data it cannot read.
//!
//! Main parts, in order: document type and encoding constants, `register`, the Objective-C
//! initialiser, decoding of the bytes, and the building of the attribute runs.

use std::sync::atomic::{AtomicBool, Ordering};

use super::attributed_runs::{save_runs, AttributeRun};
use super::html_text::{self, TextStyle};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::make_color;
use crate::apple::screens::controls;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// The value of `NSDocumentTypeDocumentAttribute` itself.
const DOCUMENT_TYPE_KEY: &str = "DocumentType";
const ENCODING_KEY: &str = "CharacterEncoding";
const HTML_TYPE: &str = "NSHTML";
const PLAIN_TYPE: &str = "NSPlainText";
const RICH_TEXT_TYPE: &str = "NSRTF";
const RICH_TEXT_WITH_FILES_TYPE: &str = "NSRTFD";
/// `NSStringEncoding` values.
const UTF8_ENCODING: usize = 4;
const LATIN1_ENCODING: usize = 5;
const WINDOWS_LATIN1_ENCODING: usize = 12;
/// `NSFileReadCorruptFileError` in `NSCocoaErrorDomain`.
const CORRUPT_FILE_ERROR: isize = 259;
/// How far into an HTML document its `charset` is looked for.
const CHARSET_SEARCH_BYTES: usize = 1024;
/// `UIFontDescriptor` symbolic traits.
const ITALIC_TRAIT: isize = 1;
const BOLD_TRAIT: isize = 2;
const SINGLE_LINE_STYLE: i64 = 1;

/// Registers the document type constants and `-initWithData:options:documentAttributes:error:`.
pub(super) fn register(registry: &mut Registry) {
    registry.data("NSDocumentTypeDocumentAttribute", leak(string::make(DOCUMENT_TYPE_KEY)));
    for (name, value) in [
        ("NSCharacterEncodingDocumentAttribute", ENCODING_KEY),
        ("NSHTMLTextDocumentType", HTML_TYPE),
        ("NSPlainTextDocumentType", PLAIN_TYPE),
        ("NSRTFTextDocumentType", RICH_TEXT_TYPE),
        ("NSRTFDTextDocumentType", RICH_TEXT_WITH_FILES_TYPE),
    ] {
        registry.data(name, leak(string::make(value)));
    }
    methods(
        runtime::class_named("NSAttributedString"),
        &[(
            "initWithData:options:documentAttributes:error:",
            init_with_data as usize,
        )],
    );
}

extern "C" fn init_with_data(
    this: Id,
    _: Sel,
    contents: Id,
    options: Id,
    document_attributes: *mut Id,
    error: *mut Id,
) -> Id {
    let bytes = if contents == 0 {
        None
    } else {
        Some(data::bytes(contents))
    };
    let document_type = bytes.as_deref().map(|bytes| {
        let asked = option(options, DOCUMENT_TYPE_KEY);
        if asked == 0 {
            sniff(bytes).to_string()
        } else {
            string::get(asked)
        }
    });
    let encoding = match option(options, ENCODING_KEY) {
        0 => None,
        number => Some(collections::number_as_i64(number) as usize),
    };
    let read = match (bytes.as_deref(), document_type.as_deref()) {
        (Some(bytes), Some(HTML_TYPE)) => decode_html(bytes, encoding).map(|html| store_html(this, &html)),
        (Some(bytes), Some(PLAIN_TYPE)) => decode_plain(bytes, encoding).map(|text| store_plain(this, &text)),
        (_, other) => {
            crate::log!(
                "attributed string: document type {} cannot be read",
                other.unwrap_or("(no data)")
            );
            None
        }
    };
    if read.is_none() {
        if !error.is_null() {
            let made = extras::error(
                "NSCocoaErrorDomain",
                CORRUPT_FILE_ERROR,
                "The file couldn't be opened because it isn't in the correct format.",
            );
            unsafe { *error = counted::autorelease(made) };
        }
        // An initialiser that answers nil lets go of its object.
        runtime::send(this, "release", &[]);
        return 0;
    }
    if !document_attributes.is_null() {
        let key = string::make(DOCUMENT_TYPE_KEY);
        let value = string::make(document_type.as_deref().unwrap_or(PLAIN_TYPE));
        let dictionary = collections::dictionary_from(&[(key, value)]);
        counted::release(key);
        counted::release(value);
        unsafe { *document_attributes = counted::autorelease(dictionary) };
    }
    this
}

/// The entry of the options dictionary under `key`, or nil.
fn option(options: Id, key: &str) -> Id {
    if options == 0 {
        return 0;
    }
    collections::dictionary_pairs(options)
        .into_iter()
        .find(|&(name, _)| string::is_string(name) && string::get(name) == key)
        .map_or(0, |(_, value)| value)
}

/// The document type of data given without one.
fn sniff(bytes: &[u8]) -> &'static str {
    let head = &bytes[..bytes.len().min(CHARSET_SEARCH_BYTES)];
    // UTF-16 text reads as markup only after its byte order mark has been obeyed.
    let start = decode_marked(head)
        .unwrap_or_else(|| String::from_utf8_lossy(head).into_owned())
        .to_ascii_lowercase();
    let start = start.trim_start();
    if start.starts_with("<!doctype html") || start.starts_with("<html") {
        HTML_TYPE
    } else if start.starts_with("{\\rtf") {
        RICH_TEXT_TYPE
    } else {
        PLAIN_TYPE
    }
}

/// Text that says its own encoding with a byte order mark.
fn decode_marked(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(rest).into_owned());
    }
    let (rest, big_endian) = bytes
        .strip_prefix(&[0xFF, 0xFE])
        .map(|rest| (rest, false))
        .or_else(|| bytes.strip_prefix(&[0xFE, 0xFF]).map(|rest| (rest, true)))?;
    let units: Vec<u16> = rest
        .chunks_exact(2)
        .map(|pair| {
            if big_endian {
                u16::from_be_bytes([pair[0], pair[1]])
            } else {
                u16::from_le_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// The bytes read as `NSString` reads them in `encoding`, or `None` if they are not that.
fn decode_as(bytes: &[u8], encoding: usize) -> Option<String> {
    let contents = data::make(bytes);
    let empty = runtime::send(runtime::class_named("NSString"), "alloc", &[]);
    let text = runtime::send(empty, "initWithData:encoding:", &[contents, encoding]);
    counted::release(contents);
    if text == 0 {
        // A refused initialiser here leaves the empty string to us.
        counted::release(empty);
        return None;
    }
    let read = string::get(text);
    counted::release(text);
    Some(read)
}

/// HTML in the asked encoding, else the one it names, else Windows Latin 1 (as WebKit assumes).
fn decode_html(bytes: &[u8], encoding: Option<usize>) -> Option<String> {
    if let Some(marked) = decode_marked(bytes) {
        return Some(marked);
    }
    let encoding = encoding.unwrap_or_else(|| {
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(CHARSET_SEARCH_BYTES)]).to_ascii_lowercase();
        let named = start.split_once("charset=").map(|(_, after)| {
            let after = after.trim_start_matches(['"', '\'']);
            let end = after
                .find(|character: char| !character.is_ascii_alphanumeric() && !matches!(character, '-' | '_'))
                .unwrap_or(after.len());
            &after[..end]
        });
        match named {
            Some("utf-8" | "utf8") => UTF8_ENCODING,
            _ => WINDOWS_LATIN1_ENCODING,
        }
    });
    decode_as(bytes, encoding)
}

/// Plain text in the asked encoding, else UTF-8, else Latin 1.
fn decode_plain(bytes: &[u8], encoding: Option<usize>) -> Option<String> {
    if let Some(marked) = decode_marked(bytes) {
        return Some(marked);
    }
    match encoding {
        Some(encoding) => decode_as(bytes, encoding),
        None => decode_as(bytes, UTF8_ENCODING).or_else(|| decode_as(bytes, LATIN1_ENCODING)),
    }
}

fn store_plain(this: Id, text: &str) {
    let length = text.encode_utf16().count();
    let runs = if length == 0 {
        Vec::new()
    } else {
        vec![AttributeRun {
            length,
            attributes: Vec::new(),
        }]
    };
    save_runs(this, text, runs);
}

fn store_html(this: Id, html: &str) {
    static REPORTED_STYLE_SHEET: AtomicBool = AtomicBool::new(false);
    let document = html_text::parse(html);
    if document.has_style_sheet && !REPORTED_STYLE_SHEET.swap(true, Ordering::Relaxed) {
        crate::log!("attributed string: HTML style sheets and classes are not applied");
    }
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut made = Vec::new();
    for piece in &document.pieces {
        text.push_str(&piece.text);
        runs.push(AttributeRun {
            length: piece.text.encode_utf16().count(),
            attributes: attributes_of(&piece.style, &mut made),
        });
    }
    save_runs(this, &text, runs);
    // The runs hold their own references now.
    for object in made {
        counted::release(object);
    }
}

/// The attributes of one style, in key order. Objects created here are added to `made`.
fn attributes_of(style: &TextStyle, made: &mut Vec<Id>) -> Vec<(String, Id)> {
    let black = [0.0, 0.0, 0.0, 1.0];
    let color = make_color(style.color.unwrap_or(black));
    made.push(color);
    let mut pairs = vec![("NSColor".to_string(), color), ("NSFont".to_string(), font_of(style))];
    if let Some(target) = &style.link {
        let address = string::make(target);
        let url = runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[address]);
        counted::release(address);
        made.push(url);
        pairs.push(("NSLink".to_string(), url));
    }
    if let Some(alignment) = style.alignment {
        let empty = runtime::send(runtime::class_named("NSMutableParagraphStyle"), "alloc", &[]);
        let paragraph = runtime::send(empty, "init", &[]);
        runtime::send(paragraph, "setAlignment:", &[alignment as usize]);
        made.push(paragraph);
        pairs.push(("NSParagraphStyle".to_string(), paragraph));
    }
    for (wanted, key) in [
        (style.strikethrough, "NSStrikethrough"),
        (style.underline, "NSUnderline"),
    ] {
        if wanted {
            let single = collections::number_int(SINGLE_LINE_STYLE);
            made.push(single);
            pairs.push((key.to_string(), single));
        }
    }
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

/// The `UIFont` for a style; without a family, iOS's importer uses Times New Roman.
fn font_of(style: &TextStyle) -> Id {
    let family = style.family.as_deref().unwrap_or("serif");
    let traits = if style.bold { BOLD_TRAIT } else { 0 } | if style.italic { ITALIC_TRAIT } else { 0 };
    let suffix = match (style.bold, style.italic) {
        (true, true) => "-BoldItalic",
        (true, false) => "-Bold",
        (false, true) => "-Italic",
        (false, false) => "",
    };
    let name = match family.to_ascii_lowercase().as_str() {
        "-apple-system" | "system-ui" | "-apple-system-body" => return controls::system_font(traits, style.size),
        "serif" | "times" | "times new roman" => match suffix {
            "" => "TimesNewRomanPSMT".to_string(),
            _ => format!("TimesNewRomanPS{suffix}MT"),
        },
        // Their slanted faces are called Oblique.
        "sans-serif" | "helvetica" => format!("Helvetica{}", suffix.replace("Italic", "Oblique")),
        "monospace" | "courier" => format!("Courier{}", suffix.replace("Italic", "Oblique")),
        _ => format!("{family}{suffix}"),
    };
    controls::font(&name, style.size)
}

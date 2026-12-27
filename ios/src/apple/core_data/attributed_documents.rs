//! Reads an attributed string out of document data: plain text, HTML, or Rich Text with or without files.
//!
//! Used by `super::attributed`, which calls `register` after making `NSAttributedString`. Uses
//! `super::{html_text, attributed_runs, collections, data, file_wrapper, rich_text, string}`, `screens::controls`
//! (fonts), `graphics::drawing` (colours), `services::extras` (errors), `shared`, `apple_objects::runtime`,
//! and `loader::symbols`.
//!
//! Main parts, in order: document type and encoding constants, `register`, the Objective-C
//! initialisers, decoding of the bytes, and the building of the attribute runs.

use std::sync::atomic::{AtomicBool, Ordering};

use super::attributed_runs::{pairs_from_dictionary, save_runs, AttributeRun};
use super::html_text::{self, TextStyle};
use super::rich_text::{self, attributes, facts};
use crate::apple::core_data::files::{file_error, give, Doing};
use crate::apple::core_data::{collections, data, file_wrapper, string};
use crate::apple::graphics::drawing::{apple_face, face_with_traits, make_color};
use crate::apple::screens::controls;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// The value of `NSDocumentTypeDocumentAttribute` itself.
pub(super) const DOCUMENT_TYPE_KEY: &str = "DocumentType";
pub(super) const ENCODING_KEY: &str = "CharacterEncoding";
pub(super) const HTML_TYPE: &str = "NSHTML";
pub(super) const PLAIN_TYPE: &str = "NSPlainText";
pub(super) const RICH_TEXT_TYPE: &str = "NSRTF";
pub(super) const RICH_TEXT_WITH_FILES_TYPE: &str = "NSRTFD";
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
/// How data with a whole package in it starts.
const PACKAGE_START: &[u8] = b"rtfd\0\0\0\0";
/// The text of a package lies in this file.
pub(super) const PACKAGE_TEXT: &str = "TXT.rtf";
/// The paper Apple takes for documents that name none, and its top, left, bottom and right margins.
const PAGE_SIZE: [f64; 2] = [612.0, 792.0];
const PAGE_MARGINS: [f64; 4] = [72.0, 90.0, 72.0, 90.0];
const DEFAULTS_KEY: &str = "DefaultAttributes";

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
        &[
            (
                "initWithData:options:documentAttributes:error:",
                init_with_data as usize,
            ),
            ("initWithURL:options:documentAttributes:error:", init_with_url as usize),
        ],
    );
    methods(
        runtime::class_named("NSMutableAttributedString"),
        &[
            (
                "readFromData:options:documentAttributes:error:",
                read_from_data as usize,
            ),
            ("readFromURL:options:documentAttributes:error:", read_from_url as usize),
        ],
    );
}

/// What a document held besides its text: Apple's facts, or the number of Cocoa's error.
type Read = Result<Vec<(&'static str, rich_text::Fact)>, isize>;

extern "C" fn init_with_data(
    this: Id,
    _: Sel,
    contents: Id,
    options: Id,
    document_attributes: *mut Id,
    error: *mut Id,
) -> Id {
    let read = match contents {
        0 => Err(CORRUPT_FILE_ERROR),
        _ => read_bytes(this, &data::bytes(contents), options, None),
    };
    finish(this, read, document_attributes, error)
}

extern "C" fn init_with_url(
    this: Id,
    _: Sel,
    url: Id,
    options: Id,
    document_attributes: *mut Id,
    error: *mut Id,
) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    let path = if path == 0 { String::new() } else { string::get(path) };
    if !std::path::Path::new(&path).is_dir() {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(problem) => {
                give(error, file_error(Doing::Reading, &path, &problem));
                runtime::send(this, "release", &[]);
                return 0;
            }
        };
        let ending = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        let named = matches!(ending.as_str(), "html" | "htm").then_some(HTML_TYPE);
        let read = read_bytes(this, &bytes, options, named);
        return finish(this, read, document_attributes, error);
    }
    let empty = runtime::send(runtime::class_named("NSFileWrapper"), "alloc", &[]);
    let wrapper = runtime::send(empty, "initWithURL:options:error:", &[url, 0, error as usize]);
    if wrapper == 0 {
        runtime::send(this, "release", &[]);
        return 0;
    }
    let read = read_package(this, wrapper);
    counted::release(wrapper);
    finish(this, read, document_attributes, error)
}

/// Hands out the facts, or the error; answers `this`, or nil when nothing was read.
fn finish(this: Id, read: Read, document_attributes: *mut Id, error: *mut Id) -> Id {
    match read {
        Ok(known) => {
            if !document_attributes.is_null() {
                let dictionary = facts::to_dictionary(&known);
                unsafe { *document_attributes = counted::autorelease(dictionary) };
            }
            this
        }
        Err(code) => {
            let words = "The file couldn't be opened because it isn't in the correct format.";
            give(
                error,
                counted::autorelease(extras::error("NSCocoaErrorDomain", code, words)),
            );
            // An initialiser that answers nil lets go of its object.
            runtime::send(this, "release", &[]);
            0
        }
    }
}

/// Replaces the text with the document that `read` makes of a new string.
fn replace_with(this: Id, read: impl FnOnce(Id) -> Id) -> bool {
    let empty = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    let fresh = read(empty);
    if fresh == 0 {
        return false;
    }
    runtime::send(this, "setAttributedString:", &[fresh]);
    counted::release(fresh);
    true
}

extern "C" fn read_from_data(
    this: Id,
    selector: Sel,
    contents: Id,
    options: Id,
    facts: *mut Id,
    error: *mut Id,
) -> bool {
    replace_with(this, |fresh| {
        init_with_data(fresh, selector, contents, options, facts, error)
    })
}

extern "C" fn read_from_url(this: Id, selector: Sel, url: Id, options: Id, facts: *mut Id, error: *mut Id) -> bool {
    replace_with(this, |fresh| init_with_url(fresh, selector, url, options, facts, error))
}

fn read_bytes(this: Id, bytes: &[u8], options: Id, named: Option<&str>) -> Read {
    let document_type = match (option(options, DOCUMENT_TYPE_KEY), named) {
        (0, Some(named)) => named.to_string(),
        (0, None) => sniff(bytes).to_string(),
        (asked, _) => string::get(asked),
    };
    let encoding = match option(options, ENCODING_KEY) {
        0 => None,
        number => Some(collections::number_as_i64(number) as usize),
    };
    match document_type.as_str() {
        HTML_TYPE => {
            let html = decode_html(bytes, encoding).ok_or(CORRUPT_FILE_ERROR)?;
            store_html(this, &html);
        }
        PLAIN_TYPE => {
            let text = decode_plain(bytes, encoding).ok_or(CORRUPT_FILE_ERROR)?;
            store_plain(this, &text, option(options, DEFAULTS_KEY));
        }
        RICH_TEXT_TYPE => return read_rich_text(this, bytes, 0),
        RICH_TEXT_WITH_FILES_TYPE => {
            let contents = data::make(bytes);
            let empty = runtime::send(runtime::class_named("NSFileWrapper"), "alloc", &[]);
            let wrapper = runtime::send(empty, "initWithSerializedRepresentation:", &[contents]);
            counted::release(contents);
            if wrapper == 0 {
                return Err(CORRUPT_FILE_ERROR);
            }
            let read = read_package(this, wrapper);
            counted::release(wrapper);
            return read;
        }
        other => {
            crate::log!("attributed string: document type {other} cannot be read");
            return Err(CORRUPT_FILE_ERROR);
        }
    }
    let words = |text: &str| rich_text::Fact::Words(text.to_string());
    if document_type == PLAIN_TYPE {
        let encoding = encoding.unwrap_or(match std::str::from_utf8(bytes) {
            Ok(_) => UTF8_ENCODING,
            Err(_) => LATIN1_ENCODING,
        });
        return Ok(vec![
            (DOCUMENT_TYPE_KEY, words(PLAIN_TYPE)),
            (ENCODING_KEY, rich_text::Fact::Whole(encoding as i64)),
            ("UTI", words("public.plain-text")),
        ]);
    }
    let [top, left, bottom, right] = PAGE_MARGINS;
    Ok(vec![
        (DOCUMENT_TYPE_KEY, words(HTML_TYPE)),
        ("UTI", words("public.html")),
        ("Converted", rich_text::Fact::Whole(-1)),
        ("PaperSize", rich_text::Fact::Size(PAGE_SIZE[0], PAGE_SIZE[1])),
        ("PaperMargin", rich_text::Fact::Edges(PAGE_MARGINS)),
        ("TopMargin", rich_text::Fact::Number(top)),
        ("LeftMargin", rich_text::Fact::Number(left)),
        ("BottomMargin", rich_text::Fact::Number(bottom)),
        ("RightMargin", rich_text::Fact::Number(right)),
    ])
}

/// Reads the text of a package whose other files hang in it.
fn read_package(this: Id, wrapper: Id) -> Read {
    let contents = match file_wrapper::is_folder(wrapper, 0) {
        true => match collections::dictionary_named(file_wrapper::inner_wrappers(wrapper, 0), PACKAGE_TEXT) {
            0 => return Err(CORRUPT_FILE_ERROR),
            text => file_wrapper::file_contents(text, 0),
        },
        false => return Err(CORRUPT_FILE_ERROR),
    };
    let mut known = read_rich_text(this, &data::bytes(contents), wrapper)?;
    for (name, fact) in &mut known {
        match *name {
            "DocumentType" => *fact = rich_text::Fact::Words(RICH_TEXT_WITH_FILES_TYPE.to_string()),
            "UTI" => *fact = rich_text::Fact::Words("com.apple.rtfd".to_string()),
            _ => {}
        }
    }
    Ok(known)
}

/// Reads Rich Text; `package` holds the files it speaks of, if any.
fn read_rich_text(this: Id, bytes: &[u8], package: Id) -> Read {
    let document = rich_text::read(bytes)?;
    let files = match package {
        0 => 0,
        package => file_wrapper::inner_wrappers(package, 0),
    };
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut made = Vec::new();
    // Paragraphs in a row that are set the same way share one style.
    let mut last_style: Option<(&rich_text::Paragraph, Id)> = None;
    for piece in &document.pieces {
        let attachment = match &piece.look.attachment {
            Some(name) => {
                let file = if files == 0 {
                    0
                } else {
                    collections::dictionary_named(files, name)
                };
                if file == 0 {
                    continue;
                }
                let empty = runtime::send(runtime::class_named("NSTextAttachment"), "alloc", &[]);
                let attachment = runtime::send(empty, "init", &[]);
                runtime::send(attachment, "setFileWrapper:", &[file]);
                made.push(attachment);
                Some(attachment)
            }
            None => None,
        };
        let style = piece.paragraph.as_ref().map(|paragraph| match last_style {
            Some((last, style)) if last == paragraph => style,
            _ => {
                let style = attributes::style_of(paragraph);
                made.push(style);
                last_style = Some((paragraph, style));
                style
            }
        });
        text.push_str(&piece.text);
        runs.push(AttributeRun {
            length: piece.text.encode_utf16().count(),
            attributes: attributes::attributes_of(&piece.look, style, attachment, &mut made),
        });
    }
    save_runs(this, &text, runs);
    // The runs hold their own references now.
    made.into_iter().for_each(counted::release);
    Ok(document.facts)
}

/// The entry of the options dictionary under `key`, or nil.
pub(super) fn option(options: Id, key: &str) -> Id {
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
    if bytes.starts_with(PACKAGE_START) {
        return RICH_TEXT_WITH_FILES_TYPE;
    }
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

/// Plain text looks the way the program asked for, if it did.
fn store_plain(this: Id, text: &str, defaults: Id) {
    let length = text.encode_utf16().count();
    let runs = if length == 0 {
        Vec::new()
    } else {
        vec![AttributeRun {
            length,
            attributes: pairs_from_dictionary(defaults),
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
        // Apple's families name their bold and slanted faces in many ways; others follow the usual one.
        _ => apple_face(family)
            .and_then(|plain| face_with_traits(plain, traits as u32))
            .map_or_else(|| format!("{family}{suffix}"), str::to_string),
    };
    controls::font(&name, style.size)
}

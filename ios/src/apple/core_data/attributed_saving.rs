//! Writes an attributed string as a document: plain text, a web page, or Rich Text with or without files.
//!
//! Used by `super::attributed`, which calls `register` after making `NSAttributedString`.
//! Uses `super::{attributed_documents, attributed_runs, collections, data, file_wrapper, rich_text, string}`
//! and `shared`.
//!
//! Main parts, in order: `register`, the two messages, the kinds of documents, and the files that go along.

use super::attributed_documents::{
    option, DOCUMENT_TYPE_KEY, ENCODING_KEY, HTML_TYPE, PACKAGE_TEXT, PLAIN_TYPE, RICH_TEXT_TYPE,
    RICH_TEXT_WITH_FILES_TYPE,
};
use super::attributed_runs::{lookup_attribute, slice_runs};
use super::rich_text::{attributes, facts, web_writer, writer, Document, Piece};
use crate::apple::core_data::files::give;
use crate::apple::core_data::{attributed, collections, data, file_wrapper, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSTextWriteInapplicableDocumentTypeError` in `NSCocoaErrorDomain`.
const UNKNOWN_KIND_ERROR: usize = 66062;
/// `NSFileWriteInapplicableStringEncodingError` in `NSCocoaErrorDomain`.
const WRONG_ENCODING_ERROR: usize = 517;
/// `NSMacOSRomanStringEncoding`, in which plain text is written unless the program names another.
const USUAL_ENCODING: usize = 30;

pub(super) fn register() {
    methods(
        runtime::class_named("NSAttributedString"),
        &[
            ("dataFromRange:documentAttributes:error:", data_from_range as usize),
            (
                "fileWrapperFromRange:documentAttributes:error:",
                file_wrapper_from_range as usize,
            ),
        ],
    );
}

extern "C-unwind" fn data_from_range(this: Id, _: Sel, range: string::Range, about: Id, error: *mut Id) -> Id {
    let Some(kind) = checked_kind(this, range, about, error) else {
        return 0;
    };
    let bytes = match kind.as_str() {
        PLAIN_TYPE => return plain_text(this, range, about, error),
        RICH_TEXT_WITH_FILES_TYPE => {
            let folder = package(this, range, about);
            let packed = file_wrapper::packed_form(folder, 0);
            counted::release(folder);
            return packed;
        }
        HTML_TYPE => {
            let folder = file_wrapper::make_folder();
            let page = web_writer::write(&document(this, range, about, folder));
            counted::release(folder);
            page.into_bytes()
        }
        _ => writer::write(&document(this, range, about, 0), false),
    };
    counted::autorelease(data::make(&bytes))
}

extern "C-unwind" fn file_wrapper_from_range(
    this: Id,
    selector: Sel,
    range: string::Range,
    about: Id,
    error: *mut Id,
) -> Id {
    let Some(kind) = checked_kind(this, range, about, error) else {
        return 0;
    };
    if kind == RICH_TEXT_WITH_FILES_TYPE {
        return counted::autorelease(package(this, range, about));
    }
    match data_from_range(this, selector, range, about, error) {
        0 => 0,
        contents => counted::autorelease(file_wrapper::make_file(contents, None)),
    }
}

/// The kind of document asked for, if the range and the kind can be used.
fn checked_kind(this: Id, range: string::Range, about: Id, error: *mut Id) -> Option<String> {
    let length = attributed::text(this).encode_utf16().count();
    if range.location.checked_add(range.length).is_none_or(|end| end > length) {
        let reason = format!(
            "NSMutableRLEArray replaceObjectsInRange:withObject:length:: Out of bounds ({}, {})",
            range.location, range.length
        );
        collections::raise_named("NSRangeException", reason);
        return None;
    }
    let kind = match option(about, DOCUMENT_TYPE_KEY) {
        0 => String::new(),
        kind => string::get(kind),
    };
    let known = [PLAIN_TYPE, HTML_TYPE, RICH_TEXT_TYPE, RICH_TEXT_WITH_FILES_TYPE];
    if known.contains(&kind.as_str()) {
        return Some(kind);
    }
    give(error, plain_error(UNKNOWN_KIND_ERROR));
    None
}

/// Cocoa's error with this number and no more details.
fn plain_error(code: usize) -> Id {
    let class = runtime::class_named("NSError");
    let domain = string::hand_out("NSCocoaErrorDomain");
    runtime::send(class, "errorWithDomain:code:userInfo:", &[domain, code, 0])
}

fn plain_text(this: Id, range: string::Range, about: Id, error: *mut Id) -> Id {
    let units: Vec<u16> = attributed::text(this).encode_utf16().collect();
    let part = String::from_utf16_lossy(&units[range.location..range.location + range.length]);
    let encoding = match option(about, ENCODING_KEY) {
        0 => USUAL_ENCODING,
        number => collections::number_as_i64(number) as usize,
    };
    let contents = runtime::send(string::hand_out(&part), "dataUsingEncoding:", &[encoding]);
    if contents == 0 {
        give(error, plain_error(WRONG_ENCODING_ERROR));
    }
    contents
}

/// A new folder with the text and the files in it.
fn package(this: Id, range: string::Range, about: Id) -> Id {
    let folder = file_wrapper::make_folder();
    let bytes = writer::write(&document(this, range, about, folder), true);
    let contents = data::make(&bytes);
    let text = file_wrapper::make_file(contents, Some(PACKAGE_TEXT));
    counted::release(contents);
    file_wrapper::add_wrapper(folder, 0, text);
    counted::release(text);
    folder
}

/// The text with its looks. Attached files are put into `folder` and named as they are there.
fn document(this: Id, range: string::Range, about: Id, folder: Id) -> Document {
    let units: Vec<u16> = attributed::text(this).encode_utf16().collect();
    let end = range.location + range.length;
    let mut place = range.location;
    let mut pieces = Vec::new();
    for run in slice_runs(&attributed::runs_of(this), range.location, end) {
        let mut look = attributes::look_of(&run.attributes);
        let attachment = lookup_attribute(&run.attributes, "NSAttachment").filter(|_| folder != 0);
        if let Some(attachment) = attachment {
            let file = runtime::send(attachment, "fileWrapper", &[]);
            if file != 0 {
                look.attachment = Some(string::get(file_wrapper::add_wrapper(folder, 0, file)));
            }
        }
        let style = lookup_attribute(&run.attributes, "NSParagraphStyle");
        pieces.push(Piece {
            text: String::from_utf16_lossy(&units[place..place + run.length]),
            look,
            paragraph: style.map(attributes::paragraph_of),
        });
        place += run.length;
    }
    Document {
        pieces,
        facts: facts::from_dictionary(about),
    }
}

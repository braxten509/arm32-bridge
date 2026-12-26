//! Markdown for Objective-C code: its options, source positions, and `initWithMarkdown...`.
//!
//! Used by `super::register`. Uses our Swift library `libswiftFoundation` for the reading, loaded when a
//! game first asks, and `super::value_objects` for the two small classes.
//!
//! Main parts, in order: `register`, the options and positions, the calls of `NSAttributedString`, and
//! finding a call of the Swift library.

use super::value_objects::{fill, register_values, Kind, Values};
use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::images;
use crate::loader::load::{self, Opened};

const INSTANCE_SIZE: usize = 8;
const SWIFT_FOUNDATION: &str = "/usr/lib/swift/libswiftFoundation.dylib";
const NOT_FOUND: usize = isize::MAX as usize;

const OPTIONS: Values = &[
    ("allowsExtendedAttributes", Kind::Number),
    ("interpretedSyntax", Kind::Number),
    ("failurePolicy", Kind::Number),
    ("languageCode", Kind::Object),
    ("appliesSourcePositionAttributes", Kind::Number),
];
const POSITION: Values = &[
    ("startLine", Kind::Number),
    ("startColumn", Kind::Number),
    ("endLine", Kind::Number),
    ("endColumn", Kind::Number),
];

/// Registers the two classes and the calls of `NSAttributedString`.
pub(super) fn register() {
    let options = define_class("NSAttributedStringMarkdownParsingOptions", "NSObject", INSTANCE_SIZE);
    register_values(options, OPTIONS);
    methods(
        options,
        &[
            ("allowsExtendedAttributes", allows_extended as usize),
            ("setAllowsExtendedAttributes:", set_allows_extended as usize),
            ("interpretedSyntax", syntax as usize),
            ("setInterpretedSyntax:", set_syntax as usize),
            ("failurePolicy", failure_policy as usize),
            ("setFailurePolicy:", set_failure_policy as usize),
            ("languageCode", language_code as usize),
            ("setLanguageCode:", set_language_code as usize),
            ("appliesSourcePositionAttributes", applies_positions as usize),
            ("setAppliesSourcePositionAttributes:", set_applies_positions as usize),
        ],
    );
    let position = define_class("NSAttributedStringMarkdownSourcePosition", "NSObject", INSTANCE_SIZE);
    register_values(position, POSITION);
    methods(
        position,
        &[
            (
                "initWithStartLine:startColumn:endLine:endColumn:",
                init_position as usize,
            ),
            ("startLine", start_line as usize),
            ("startColumn", start_column as usize),
            ("endLine", end_line as usize),
            ("endColumn", end_column as usize),
            ("rangeInString:", range_in_string as usize),
        ],
    );
    methods(
        runtime::class_named("NSAttributedString"),
        &[
            ("initWithMarkdown:options:baseURL:error:", init_with_markdown as usize),
            (
                "initWithMarkdownString:options:baseURL:error:",
                init_with_markdown_text as usize,
            ),
            (
                "initWithContentsOfMarkdownFileAtURL:options:baseURL:error:",
                init_with_markdown_file as usize,
            ),
            ("attributedStringByInflectingString", inflected as usize),
        ],
    );
}

define_property!(
    allows_extended,
    set_allows_extended,
    "allowsExtendedAttributes",
    bool,
    false
);
define_property!(syntax, set_syntax, "interpretedSyntax", isize, 0);
define_property!(failure_policy, set_failure_policy, "failurePolicy", isize, 0);
define_property!(language_code, set_language_code, "languageCode", copy, 0);
define_property!(
    applies_positions,
    set_applies_positions,
    "appliesSourcePositionAttributes",
    bool,
    false
);

extern "C" fn init_position(
    this: Id,
    _: Sel,
    start_line: usize,
    start_column: usize,
    end_line: usize,
    end_column: usize,
) -> Id {
    let values = [start_line, start_column, end_line, end_column];
    for (&(name, kind), value) in POSITION.iter().zip(values) {
        fill(this, &[(name, kind, value as u64)]);
    }
    this
}

fn number(this: Id, name: &'static str) -> usize {
    property_get(this, name).unwrap_or(0) as usize
}

extern "C" fn start_line(this: Id, _: Sel) -> usize {
    number(this, "startLine")
}

extern "C" fn start_column(this: Id, _: Sel) -> usize {
    number(this, "startColumn")
}

extern "C" fn end_line(this: Id, _: Sel) -> usize {
    number(this, "endLine")
}

extern "C" fn end_column(this: Id, _: Sel) -> usize {
    number(this, "endColumn")
}

/// The place of the position's text in the Markdown it came from, in UTF-16 units.
extern "C" fn range_in_string(this: Id, _: Sel, text: Id) -> string::Range {
    let text = string::get(text);
    let (first_line, first_column) = (number(this, "startLine"), number(this, "startColumn"));
    let (last_line, last_column) = (number(this, "endLine"), number(this, "endColumn"));
    let place = |line: usize, column: usize, after: usize| {
        let start: usize = text
            .split_inclusive('\n')
            .take(line.checked_sub(1)?)
            .map(str::len)
            .sum();
        let mut at = start + column.checked_sub(1)? + after;
        // A column in the middle of a letter means the whole letter.
        while at < text.len() && !text.is_char_boundary(at) {
            at += 1;
        }
        text.get(..at).map(|before| before.encode_utf16().count())
    };
    match (place(first_line, first_column, 0), place(last_line, last_column, 1)) {
        (Some(start), Some(end)) if start <= end => string::Range {
            location: start,
            length: end - start,
        },
        _ => string::Range {
            location: NOT_FOUND,
            length: NOT_FOUND,
        },
    }
}

extern "C" fn init_with_markdown(this: Id, _: Sel, markdown: Id, options: Id, base: Id, error: *mut Id) -> Id {
    type Read = extern "C" fn(Id, Id, Id, *mut Id) -> Id;
    let Some(read) = swift_call("_gamebridge_read_markdown") else {
        counted::release(this);
        return 0;
    };
    let read: Read = unsafe { std::mem::transmute(read) };
    let mut failure: Id = 0;
    let made = read(markdown, options, base, &mut failure);
    if made == 0 {
        if !error.is_null() {
            unsafe { *error = counted::autorelease(failure) };
        }
        counted::release(this);
        return 0;
    }
    let made = counted::autorelease(made);
    runtime::send(this, "initWithAttributedString:", &[made])
}

extern "C" fn init_with_markdown_text(this: Id, selector: Sel, text: Id, options: Id, base: Id, error: *mut Id) -> Id {
    let bytes = counted::autorelease(data::make(string::get(text).as_bytes()));
    init_with_markdown(this, selector, bytes, options, base, error)
}

extern "C" fn init_with_markdown_file(this: Id, selector: Sel, file: Id, options: Id, base: Id, error: *mut Id) -> Id {
    let bytes = runtime::send(
        runtime::class_named("NSData"),
        "dataWithContentsOfURL:options:error:",
        &[file, 0, error as usize],
    );
    if bytes == 0 {
        counted::release(this);
        return 0;
    }
    init_with_markdown(this, selector, bytes, options, base, error)
}

extern "C" fn inflected(this: Id, _: Sel) -> Id {
    let Some(change) = swift_call("_gamebridge_inflected") else {
        return this;
    };
    let change: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(change) };
    counted::autorelease(change(this))
}

/// The address of a call that our Swift library offers, loading the library if need be.
fn swift_call(name: &str) -> Option<usize> {
    let opened = load::open(SWIFT_FOUNDATION, 0, false);
    let Ok(Some(Opened::Image(number))) = opened else {
        crate::log!("Markdown needs our Swift libraries, which this build lacks");
        return None;
    };
    load::find_export(&images::all_images(), number, name).map(|(address, _)| address)
}

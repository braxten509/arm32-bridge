//! `NSRegularExpression` and `NSTextCheckingResult` built on top of the Rust `regex` crate.
//!
//! Used by `crate::apple::register` so iOS code can compile regular expressions, query matches, and
//! expand replacement templates with UTF-16 `NSRange` coordinates.
//!
//! Uses `super::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: option and layout constants, `Searched` UTF-16 mapping type, `register`,
//! compilation and matching helpers, and Objective-C methods for `NSRegularExpression` and
//! `NSTextCheckingResult`.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const CASE_INSENSITIVE: usize = 1;
const ALLOW_COMMENTS: usize = 2;
const IGNORE_METACHARACTERS: usize = 4;
const DOT_MATCHES_NEWLINES: usize = 8;
const ANCHORS_MATCH_LINES: usize = 16;

// Matching options (`NSMatchingOptions`).
const MATCH_ANCHORED: usize = 4;
const MATCH_TRANSPARENT_BOUNDS: usize = 8;
const MATCH_WITHOUT_ANCHORING_BOUNDS: usize = 16;

const NOT_FOUND: usize = isize::MAX as usize;
const PAYLOAD_OFFSET: usize = 8;
const OBJECT_INSTANCE_SIZE: usize = 16;
const INVALID_PATTERN_ERROR_CODE: isize = 2048;

/// The searched slice of a string as UTF-8, paired with a map back to UTF-16 code-unit offsets.
struct Searched {
    text: String,
    /// UTF-16 position of each UTF-8 byte boundary (indexed by byte offset).
    utf16_at: Vec<usize>,
}

/// Registers `NSRegularExpression` and `NSTextCheckingResult` with the Objective-C runtime.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSRegularExpression", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[("regularExpressionWithPattern:options:error:", with_pattern as usize)],
    );
    methods(
        class,
        &[
            ("initWithPattern:options:error:", init_with_pattern as usize),
            ("numberOfMatchesInString:options:range:", number_of_matches as usize),
            ("firstMatchInString:options:range:", first_match as usize),
            (
                "rangeOfFirstMatchInString:options:range:",
                range_of_first_match as usize,
            ),
            ("matchesInString:options:range:", matches as usize),
            (
                "stringByReplacingMatchesInString:options:range:withTemplate:",
                replacing_matches as usize,
            ),
        ],
    );
    let result = define_class("NSTextCheckingResult", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        result,
        &[
            ("range", result_range as usize),
            ("rangeAtIndex:", result_range_at as usize),
            ("numberOfRanges", result_number_of_ranges as usize),
        ],
    );
}

fn compiled(object: Id) -> &'static regex::Regex {
    unsafe { &**((object + PAYLOAD_OFFSET) as *const *const regex::Regex) }
}

fn build(pattern: &str, options: usize) -> Result<regex::Regex, regex::Error> {
    let pattern = if options & IGNORE_METACHARACTERS != 0 {
        regex::escape(pattern)
    } else {
        pattern.to_string()
    };
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(options & CASE_INSENSITIVE != 0)
        .ignore_whitespace(options & ALLOW_COMMENTS != 0)
        .dot_matches_new_line(options & DOT_MATCHES_NEWLINES != 0)
        .multi_line(options & ANCHORS_MATCH_LINES != 0)
        .build()
}

extern "C" fn init_with_pattern(this: Id, _: Sel, pattern: Id, options: usize, error: *mut Id) -> Id {
    let text = string::get(pattern);
    match build(&text, options) {
        Ok(compiled_pattern) => {
            unsafe {
                *((this + PAYLOAD_OFFSET) as *mut *const regex::Regex) = Box::into_raw(Box::new(compiled_pattern))
            };
            this
        }
        Err(compile_error) => {
            crate::log!("regular expression {text:?} not understood: {compile_error}");
            if !error.is_null() {
                unsafe {
                    *error = extras::error(
                        "NSCocoaErrorDomain",
                        INVALID_PATTERN_ERROR_CODE,
                        &compile_error.to_string(),
                    );
                }
            }
            0
        }
    }
}

extern "C" fn with_pattern(class: Class, selector: Sel, pattern: Id, options: usize, error: *mut Id) -> Id {
    init_with_pattern(runtime::alloc_instance(class), selector, pattern, options, error)
}

fn searched(object: Id, range: Range) -> Searched {
    let units: Vec<u16> = {
        let all = string::get(object).encode_utf16().collect::<Vec<u16>>();
        let start = range.location.min(all.len());
        let end = (range.location + range.length).min(all.len());
        all[start..end].to_vec()
    };
    let text = String::from_utf16_lossy(&units);
    let mut utf16_at = vec![0; text.len() + 1];
    let mut position = range.location;
    for (byte_offset, character) in text.char_indices() {
        utf16_at[byte_offset] = position;
        position += character.len_utf16();
    }
    utf16_at[text.len()] = position;
    Searched { text, utf16_at }
}

fn to_range(found: &Searched, start: usize, end: usize) -> Range {
    let start_unit = found.utf16_at[start];
    Range {
        location: start_unit,
        length: found.utf16_at[end] - start_unit,
    }
}

fn match_result(found: &Searched, captures: &regex::Captures) -> Id {
    let ranges: Vec<Range> = (0..captures.len())
        .map(|i| match captures.get(i) {
            Some(matched) => to_range(found, matched.start(), matched.end()),
            None => Range {
                location: NOT_FOUND,
                length: 0,
            },
        })
        .collect();
    let object = runtime::alloc_instance(runtime::class_named("NSTextCheckingResult"));
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *const Vec<Range>) = Box::into_raw(Box::new(ranges)) };
    object
}

/// Collects every match while honouring matching options such as anchored stepping.
///
/// Anchored matching requires each match to begin where the previous match ended, starting at the
/// beginning of the searched range.
fn all_matches<'text>(this: Id, found: &'text Searched, options: usize) -> Vec<regex::Captures<'text>> {
    if options & (MATCH_TRANSPARENT_BOUNDS | MATCH_WITHOUT_ANCHORING_BOUNDS) != 0 {
        crate::log!(
            "regular expression: matching options {options:#x} (bounds) not supported; ^ and $ still match at the range edges"
        );
    }
    let mut list = Vec::new();
    let mut expected = 0;
    for capture in compiled(this).captures_iter(&found.text) {
        let whole = capture.get(0).unwrap();
        if options & MATCH_ANCHORED != 0 {
            if whole.start() != expected {
                break;
            }
            expected = whole.end();
        }
        list.push(capture);
    }
    list
}

extern "C" fn number_of_matches(this: Id, _: Sel, text: Id, options: usize, range: Range) -> usize {
    let found = searched(text, range);
    all_matches(this, &found, options).len()
}

extern "C" fn first_match(this: Id, _: Sel, text: Id, options: usize, range: Range) -> Id {
    let found = searched(text, range);
    match all_matches(this, &found, options).first() {
        Some(capture) => match_result(&found, capture),
        None => 0,
    }
}

extern "C" fn range_of_first_match(this: Id, _: Sel, text: Id, options: usize, range: Range) -> Range {
    let found = searched(text, range);
    match all_matches(this, &found, options)
        .first()
        .and_then(|capture| capture.get(0))
    {
        Some(matched) => to_range(&found, matched.start(), matched.end()),
        None => Range {
            location: NOT_FOUND,
            length: 0,
        },
    }
}

extern "C" fn matches(this: Id, _: Sel, text: Id, options: usize, range: Range) -> Id {
    let found = searched(text, range);
    let list: Vec<Id> = all_matches(this, &found, options)
        .iter()
        .map(|capture| match_result(&found, capture))
        .collect();
    collections::array_from(&list)
}

/// Converts Apple replacement templates (`$1`) to Rust `regex` syntax (`${1}`), keeping escapes literal.
fn template(text: &str) -> String {
    let mut output = String::new();
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                if let Some(next) = chars.next() {
                    if next == '$' {
                        output.push_str("$$");
                    } else {
                        output.push(next);
                    }
                }
            }
            '$' => {
                let mut digits = String::new();
                while let Some(digit) = chars.peek().filter(|digit| digit.is_ascii_digit()) {
                    digits.push(*digit);
                    chars.next();
                }
                if digits.is_empty() {
                    output.push_str("$$");
                } else {
                    output += &format!("${{{digits}}}");
                }
            }
            other => output.push(other),
        }
    }
    output
}

extern "C" fn replacing_matches(this: Id, _: Sel, text: Id, options: usize, range: Range, with: Id) -> Id {
    let units: Vec<u16> = string::get(text).encode_utf16().collect();
    let start = range.location.min(units.len());
    let end = (range.location + range.length).min(units.len());
    let found = searched(text, range);
    let replacement = template(&string::get(with));
    let mut middle = String::new();
    let mut last = 0;
    for capture in all_matches(this, &found, options) {
        let whole = capture.get(0).unwrap();
        middle += &found.text[last..whole.start()];
        capture.expand(&replacement, &mut middle);
        last = whole.end();
    }
    middle += &found.text[last..];
    let result = format!(
        "{}{}{}",
        String::from_utf16_lossy(&units[..start]),
        middle,
        String::from_utf16_lossy(&units[end..])
    );
    string::make(&result)
}

extern "C" fn result_range(this: Id, _: Sel) -> Range {
    let ranges = unsafe { &**((this + PAYLOAD_OFFSET) as *const *const Vec<Range>) };
    ranges.first().copied().unwrap_or(Range {
        location: NOT_FOUND,
        length: 0,
    })
}

extern "C" fn result_range_at(this: Id, _: Sel, index: usize) -> Range {
    let ranges = unsafe { &**((this + PAYLOAD_OFFSET) as *const *const Vec<Range>) };
    ranges.get(index).copied().unwrap_or(Range {
        location: NOT_FOUND,
        length: 0,
    })
}

extern "C" fn result_number_of_ranges(this: Id, _: Sel) -> usize {
    unsafe { (**((this + PAYLOAD_OFFSET) as *const *const Vec<Range>)).len() }
}

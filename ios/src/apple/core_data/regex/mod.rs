//! `NSRegularExpression` and `NSTextCheckingResult`, on the `fancy_regex` library.
//!
//! Used by `crate::apple::register`, by `NSString`'s pattern searches (`first_range`,
//! `replaced_units`) and by predicates (`compile`). Ranges are Apple's: UTF-16 positions.
//!
//! Uses `apple_syntax` (Apple's way of writing patterns), `crate::apple::core_data::{collections,
//! string}`, `crate::apple::services::extras`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: Apple's option numbers, `Expression` and `Searched`, `register`, compiling,
//! searching, replacing, then the Objective-C methods of both classes.

mod apple_syntax;

use fancy_regex::{Regex, RegexBuilder, RegexInput};

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

pub const CASE_INSENSITIVE: usize = 1;
const ALLOW_COMMENTS: usize = 2;
const IGNORE_METACHARACTERS: usize = 4;
const DOT_MATCHES_NEWLINES: usize = 8;
const ANCHORS_MATCH_LINES: usize = 16;

// Matching options (`NSMatchingOptions`).
const MATCH_REPORT_COMPLETION: usize = 2;
pub const MATCH_ANCHORED: usize = 4;
const MATCH_TRANSPARENT_BOUNDS: usize = 8;
const MATCH_WITHOUT_ANCHORING_BOUNDS: usize = 16;

/// `NSMatchingCompleted`, given to a block's last call.
const FLAG_COMPLETED: usize = 2;
/// `NSTextCheckingTypeRegularExpression`.
const RESULT_TYPE: u64 = 1 << 10;
const NOT_FOUND: Range = Range {
    location: isize::MAX as usize,
    length: 0,
};
const PAYLOAD_OFFSET: usize = 8;
const OBJECT_INSTANCE_SIZE: usize = 16;
const INVALID_PATTERN_ERROR_CODE: isize = 2048;
/// What Apple puts a backslash before in `+escapedPatternForString:`.
const PATTERN_CHARACTERS: &str = r"*?+[(){}^$|\./";
const TEMPLATE_CHARACTERS: &str = r"$\";

/// What an `NSRegularExpression` object holds.
struct Expression {
    regex: Regex,
    pattern: String,
    options: usize,
}

/// What an `NSTextCheckingResult` object holds.
struct Found {
    expression: Id,
    ranges: Vec<Range>,
}

/// The searched text as UTF-8, with a map back to UTF-16 positions.
struct Searched {
    text: String,
    /// UTF-16 position of each character's first byte (indexed by byte), and of the end.
    utf16_at: Vec<usize>,
    /// The bytes to search in; what lies outside is only looked at, for look-around and anchors.
    bytes: std::ops::Range<usize>,
    /// Whether `^` and `$` may match at the first and last byte of `text`.
    begins_text: bool,
    ends_text: bool,
}

/// Registers `NSRegularExpression` and `NSTextCheckingResult` with the Objective-C runtime.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSRegularExpression", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("regularExpressionWithPattern:options:error:", with_pattern as usize),
            ("escapedPatternForString:", escaped_pattern as usize),
            ("escapedTemplateForString:", escaped_template as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithPattern:options:error:", init_with_pattern as usize),
            ("pattern", pattern_text as usize),
            ("options", pattern_options as usize),
            ("numberOfCaptureGroups", number_of_groups as usize),
            ("copyWithZone:", copy_unchanging as usize),
            ("numberOfMatchesInString:options:range:", number_of_matches as usize),
            ("firstMatchInString:options:range:", first_match as usize),
            (
                "rangeOfFirstMatchInString:options:range:",
                range_of_first_match as usize,
            ),
            ("matchesInString:options:range:", matches as usize),
            (
                "enumerateMatchesInString:options:range:usingBlock:",
                enumerate_matches as usize,
            ),
            (
                "stringByReplacingMatchesInString:options:range:withTemplate:",
                replacing_matches as usize,
            ),
            (
                "replaceMatchesInString:options:range:withTemplate:",
                replace_matches as usize,
            ),
            (
                "replacementStringForResult:inString:offset:template:",
                replacement_for_result as usize,
            ),
        ],
    );
    let result = define_class("NSTextCheckingResult", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        result,
        &[(
            "regularExpressionCheckingResultWithRanges:count:regularExpression:",
            result_with_ranges as usize,
        )],
    );
    methods(
        result,
        &[
            ("range", result_range as usize),
            ("rangeAtIndex:", result_range_at as usize),
            ("rangeWithName:", result_range_with_name as usize),
            ("numberOfRanges", result_number_of_ranges as usize),
            ("resultType", result_type as usize),
            ("regularExpression", result_expression as usize),
            ("resultByAdjustingRangesWithOffset:", result_moved as usize),
            ("copyWithZone:", copy_unchanging as usize),
        ],
    );
}

/// Reads an Apple pattern with `NSRegularExpressionOptions`, or says what is wrong with it.
pub fn compile(pattern: &str, options: usize) -> Result<Regex, String> {
    let translated = if options & IGNORE_METACHARACTERS != 0 {
        fancy_regex::escape(pattern).into_owned()
    } else {
        apple_syntax::to_library_syntax(pattern, options & ANCHORS_MATCH_LINES != 0)
    };
    RegexBuilder::new(&translated)
        .case_insensitive(options & CASE_INSENSITIVE != 0)
        .ignore_whitespace(options & ALLOW_COMMENTS != 0)
        .dot_matches_new_line(options & DOT_MATCHES_NEWLINES != 0)
        .multi_line(options & ANCHORS_MATCH_LINES != 0)
        // As to Apple's engine, a carriage return ends a line too.
        .crlf(true)
        // Without this the library ignores what `each_match` says about the range's edges.
        .allow_input_assertion_overrides(true)
        .build()
        .map_err(|problem| problem.to_string())
}

/// Where `pattern` first matches in `range` of a text, for `NSString`'s pattern searches.
pub fn first_range(units: &[u16], pattern: &str, options: usize, matching: usize, range: Range) -> Option<Range> {
    let regex = compile_logged(pattern, options).ok()?;
    let searched = Searched::new(&regex, units, matching, range);
    let mut first = None;
    each_match(&regex, &searched, matching, |ranges| {
        first = ranges.first().copied();
        false
    });
    first
}

/// The text with every match in `range` replaced, and how many there were.
pub fn replaced_units(
    units: &[u16],
    pattern: &str,
    template: &[u16],
    options: usize,
    matching: usize,
    range: Range,
) -> (Vec<u16>, usize) {
    match compile_logged(pattern, options) {
        Ok(regex) => replace_all(&regex, units, template, matching, range),
        Err(_) => (units.to_vec(), 0),
    }
}

fn compile_logged(pattern: &str, options: usize) -> Result<Regex, String> {
    compile(pattern, options)
        .inspect_err(|problem| crate::log!("regular expression {pattern:?} not understood: {problem}"))
}

impl Searched {
    /// Normally a search sees nothing outside `range`, and `^` and `$` match at its edges.
    ///
    /// "Transparent bounds" lets look-around see past the edges; "without anchoring bounds" keeps
    /// `^` and `$` from matching there. Our library can't let a pattern do the first while its
    /// anchors match at the edges, so such a pattern sees only the range.
    fn new(regex: &Regex, units: &[u16], matching: usize, range: Range) -> Searched {
        let end = range.location.saturating_add(range.length).min(units.len());
        let start = range.location.min(end);
        let keeps_edges = matching & MATCH_WITHOUT_ANCHORING_BOUNDS == 0;
        let whole =
            matching & MATCH_TRANSPARENT_BOUNDS != 0 && !(keeps_edges && apple_syntax::has_edge_anchor(regex.as_str()));
        let shown = if whole { 0..units.len() } else { start..end };
        let text = String::from_utf16_lossy(&units[shown.clone()]);
        let mut utf16_at = vec![0; text.len() + 1];
        let mut position = shown.start;
        let mut bytes = text.len()..text.len();
        let mut end_found = false;
        for (byte, character) in text.char_indices() {
            utf16_at[byte] = position;
            if position >= start && byte < bytes.start {
                bytes.start = byte;
            }
            if position >= end && !end_found {
                bytes.end = byte;
                end_found = true;
            }
            position += character.len_utf16();
        }
        utf16_at[text.len()] = position;
        bytes.end = bytes.end.max(bytes.start);
        Searched {
            text,
            utf16_at,
            bytes,
            begins_text: keeps_edges || shown.start == 0,
            ends_text: keeps_edges || shown.end == units.len(),
        }
    }

    fn range(&self, start: usize, end: usize) -> Range {
        Range {
            location: self.utf16_at[start],
            length: self.utf16_at[end] - self.utf16_at[start],
        }
    }
}

/// Gives each match's ranges (the whole match, then its groups) to `visit` until it says no.
///
/// Anchored matching needs each match to begin where the one before it ended, the first at the
/// start of the searched range.
fn each_match(regex: &Regex, searched: &Searched, matching: usize, mut visit: impl FnMut(Vec<Range>) -> bool) {
    let mut expected = searched.bytes.start;
    let input = RegexInput::new(searched.text.as_str())
        .range(searched.bytes.clone())
        .start_text(searched.begins_text)
        .end_text(searched.ends_text);
    for captures in regex.captures_iter_input(input) {
        let captures = match captures {
            Ok(captures) => captures,
            Err(problem) => {
                crate::log!("regular expression {:?} gave up: {problem}", regex.as_str());
                return;
            }
        };
        let Some(whole) = captures.get(0) else {
            return;
        };
        if matching & MATCH_ANCHORED != 0 {
            if whole.start() != expected {
                return;
            }
            expected = whole.end();
        }
        let ranges = (0..captures.len())
            .map(|index| {
                captures
                    .get(index)
                    .map_or(NOT_FOUND, |group| searched.range(group.start(), group.end()))
            })
            .collect();
        if !visit(ranges) {
            return;
        }
    }
}

fn replace_all(regex: &Regex, units: &[u16], template: &[u16], matching: usize, range: Range) -> (Vec<u16>, usize) {
    let searched = Searched::new(regex, units, matching, range);
    let mut output = Vec::with_capacity(units.len());
    let (mut copied, mut count) = (0, 0);
    each_match(regex, &searched, matching, |ranges| {
        output.extend_from_slice(&units[copied..ranges[0].location]);
        expand_template(template, units, &ranges, 0, &mut output);
        copied = ranges[0].location + ranges[0].length;
        count += 1;
        true
    });
    output.extend_from_slice(&units[copied..]);
    (output, count)
}

/// Writes a replacement template: `$2` is a group's text, `\` makes the next character plain.
///
/// A group number takes more digits only while such a group exists, so `$10` with one group is
/// that group and a "0". `offset` is how far the text has moved since the ranges were found.
fn expand_template(template: &[u16], units: &[u16], ranges: &[Range], offset: isize, output: &mut Vec<u16>) {
    const BACKSLASH: u16 = b'\\' as u16;
    const DOLLAR: u16 = b'$' as u16;
    let digit_at = |position: usize| {
        let unit = *template.get(position)?;
        char::from_u32(unit as u32)?.to_digit(10).map(|digit| digit as usize)
    };
    let mut position = 0;
    while position < template.len() {
        let unit = template[position];
        position += 1;
        match unit {
            BACKSLASH if position < template.len() => {
                output.push(template[position]);
                position += 1;
            }
            DOLLAR if digit_at(position).is_some() => {
                let mut group = 0;
                let mut first = true;
                while let Some(digit) = digit_at(position) {
                    let longer = group * 10 + digit;
                    if !first && longer >= ranges.len() {
                        break;
                    }
                    (group, first) = (longer, false);
                    position += 1;
                }
                let Some(range) = ranges.get(group).filter(|range| range.location != NOT_FOUND.location) else {
                    continue;
                };
                let start = range.location.saturating_add_signed(offset);
                output.extend_from_slice(units.get(start..start + range.length).unwrap_or_default());
            }
            other => output.push(other),
        }
    }
}

fn payload<T>(object: Id) -> Option<&'static T> {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const *const T)).as_ref() }
}

fn set_payload<T>(object: Id, value: T) {
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut T) = Box::into_raw(Box::new(value)) };
}

fn units(object: Id) -> Vec<u16> {
    string::get(object).encode_utf16().collect()
}

fn make_string(units: &[u16]) -> Id {
    string::make(&String::from_utf16_lossy(units))
}

fn make_result(expression: Id, ranges: Vec<Range>) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSTextCheckingResult"));
    set_payload(object, Found { expression, ranges });
    object
}

extern "C" fn result_with_ranges(_: Class, _: Sel, ranges: *const Range, count: usize, expression: Id) -> Id {
    let ranges = if ranges.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(ranges, count) }.to_vec()
    };
    make_result(expression, ranges)
}

/// The same for a method call: `visit` gets the ranges of each match of the object's pattern.
fn each_match_of(this: Id, text: Id, matching: usize, range: Range, visit: impl FnMut(Vec<Range>) -> bool) {
    if let Some(expression) = payload::<Expression>(this) {
        let searched = Searched::new(&expression.regex, &units(text), matching, range);
        each_match(&expression.regex, &searched, matching, visit);
    }
}

extern "C" fn init_with_pattern(this: Id, _: Sel, pattern: Id, options: usize, error: *mut Id) -> Id {
    let pattern = string::get(pattern);
    match compile_logged(&pattern, options) {
        Ok(regex) => {
            set_payload(
                this,
                Expression {
                    regex,
                    pattern,
                    options,
                },
            );
            this
        }
        Err(problem) => {
            if !error.is_null() {
                unsafe { *error = extras::error("NSCocoaErrorDomain", INVALID_PATTERN_ERROR_CODE, &problem) };
            }
            0
        }
    }
}

extern "C" fn with_pattern(class: Class, selector: Sel, pattern: Id, options: usize, error: *mut Id) -> Id {
    init_with_pattern(runtime::alloc_instance(class), selector, pattern, options, error)
}

fn with_backslashes(text: Id, special: &str) -> Id {
    let mut output = String::new();
    for character in string::get(text).chars() {
        if special.contains(character) {
            output.push('\\');
        }
        output.push(character);
    }
    string::make(&output)
}

extern "C" fn escaped_pattern(_: Class, _: Sel, text: Id) -> Id {
    with_backslashes(text, PATTERN_CHARACTERS)
}

extern "C" fn escaped_template(_: Class, _: Sel, text: Id) -> Id {
    with_backslashes(text, TEMPLATE_CHARACTERS)
}

extern "C" fn pattern_text(this: Id, _: Sel) -> Id {
    payload::<Expression>(this).map_or(0, |expression| string::make(&expression.pattern))
}

extern "C" fn pattern_options(this: Id, _: Sel) -> usize {
    payload::<Expression>(this).map_or(0, |expression| expression.options)
}

extern "C" fn number_of_groups(this: Id, _: Sel) -> usize {
    payload::<Expression>(this).map_or(0, |expression| expression.regex.captures_len() - 1)
}

/// Neither class can change, so a copy is the object itself.
extern "C" fn copy_unchanging(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

extern "C" fn number_of_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> usize {
    let mut count = 0;
    each_match_of(this, text, matching, range, |_| {
        count += 1;
        true
    });
    count
}

extern "C" fn first_match(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Id {
    let mut result = 0;
    each_match_of(this, text, matching, range, |ranges| {
        result = make_result(this, ranges);
        false
    });
    result
}

extern "C" fn range_of_first_match(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Range {
    let mut first = NOT_FOUND;
    each_match_of(this, text, matching, range, |ranges| {
        first = ranges[0];
        false
    });
    first
}

extern "C" fn matches(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Id {
    let mut list = Vec::new();
    each_match_of(this, text, matching, range, |ranges| {
        list.push(make_result(this, ranges));
        true
    });
    collections::array_from(&list)
}

/// Calls `block(result, flags, &stop)` for each match, and once more at the end if asked to.
extern "C" fn enumerate_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range, block: usize) {
    if block == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = 0u8;
    each_match_of(this, text, matching, range, |ranges| {
        invoke(block, make_result(this, ranges), 0, &mut stop);
        stop == 0
    });
    if matching & MATCH_REPORT_COMPLETION != 0 && stop == 0 {
        invoke(block, 0, FLAG_COMPLETED, &mut stop);
    }
}

extern "C" fn replacing_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range, template: Id) -> Id {
    match payload::<Expression>(this) {
        Some(expression) => {
            make_string(&replace_all(&expression.regex, &units(text), &units(template), matching, range).0)
        }
        None => text,
    }
}

/// The same inside an `NSMutableString`; gives the number of matches.
extern "C" fn replace_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range, template: Id) -> usize {
    let Some(expression) = payload::<Expression>(this) else {
        return 0;
    };
    let (updated, count) = replace_all(&expression.regex, &units(text), &units(template), matching, range);
    if count > 0 {
        runtime::send(text, "setString:", &[make_string(&updated)]);
    }
    count
}

extern "C" fn replacement_for_result(_: Id, _: Sel, result: Id, text: Id, offset: isize, template: Id) -> Id {
    let mut output = Vec::new();
    if let Some(found) = payload::<Found>(result) {
        expand_template(&units(template), &units(text), &found.ranges, offset, &mut output);
    }
    make_string(&output)
}

fn ranges_of(result: Id) -> &'static [Range] {
    payload::<Found>(result).map_or(&[], |found| &found.ranges)
}

extern "C" fn result_range(this: Id, selector: Sel) -> Range {
    result_range_at(this, selector, 0)
}

extern "C" fn result_range_at(this: Id, _: Sel, index: usize) -> Range {
    ranges_of(this).get(index).copied().unwrap_or(NOT_FOUND)
}

extern "C" fn result_range_with_name(this: Id, _: Sel, name: Id) -> Range {
    let wanted = string::get(name);
    payload::<Found>(this)
        .and_then(|found| {
            let expression = payload::<Expression>(found.expression)?;
            let index = expression
                .regex
                .capture_names()
                .position(|known| known == Some(wanted.as_str()))?;
            found.ranges.get(index).copied()
        })
        .unwrap_or(NOT_FOUND)
}

extern "C" fn result_number_of_ranges(this: Id, _: Sel) -> usize {
    ranges_of(this).len()
}

extern "C" fn result_type(_: Id, _: Sel) -> u64 {
    RESULT_TYPE
}

extern "C" fn result_expression(this: Id, _: Sel) -> Id {
    payload::<Found>(this).map_or(0, |found| found.expression)
}

extern "C" fn result_moved(this: Id, _: Sel, offset: isize) -> Id {
    let ranges = ranges_of(this).iter().map(|range| match *range {
        Range { location, length } if location != NOT_FOUND.location => Range {
            location: location.saturating_add_signed(offset),
            length,
        },
        missing => missing,
    });
    make_result(result_expression(this, 0), ranges.collect())
}

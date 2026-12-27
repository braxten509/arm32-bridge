//! `NSRegularExpression`, on the `fancy_regex` library.
//!
//! Used by `crate::apple::register`, by `NSString`'s pattern searches (`first_range`,
//! `replacement_changes`) and by predicates (`compile`). Ranges are Apple's: UTF-16 positions.
//!
//! Uses `apple_syntax` (Apple's way of writing patterns), `detector` and `results`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::services::extras`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: Apple's option numbers, `Expression` and `Searched`, `register`, compiling,
//! searching, replacing, then the Objective-C methods.

mod apple_syntax;
pub(crate) mod detector;
mod detector_class;
mod results;

use std::hash::{DefaultHasher, Hash, Hasher};

use detector::Item;
use fancy_regex::{Regex, RegexBuilder, RegexInput};
use results::{make_result, ranges_of};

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
    looks_for: LooksFor,
    pattern: String,
    options: usize,
}

/// What is searched for: a pattern, or a detector's kinds of things.
enum LooksFor {
    Pattern(Box<Regex>),
    Kinds(u64),
}

/// The searched text as UTF-8, with a map back to UTF-16 positions.
struct Searched {
    text: String,
    /// When `Some(offset)`, every character in `text` is single-byte ASCII starting at UTF-16 `offset`.
    ascii_start: Option<usize>,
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
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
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
    results::register();
    detector_class::register();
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

/// What `NSRegularExpressionSearch` changes: each match in `range` with the text its template makes.
pub fn replacement_changes(
    units: &[u16],
    pattern: &str,
    template: &[u16],
    options: usize,
    matching: usize,
    range: Range,
) -> Vec<(Range, Vec<u16>)> {
    match compile_logged(pattern, options) {
        Ok(regex) => changes_of(&LooksFor::Pattern(Box::new(regex)), units, template, matching, range),
        Err(_) => Vec::new(),
    }
}

fn compile_logged(pattern: &str, options: usize) -> Result<Regex, String> {
    compile(pattern, options)
        .inspect_err(|problem| crate::log!("regular expression {pattern:?} not understood: {problem}"))
}

impl Expression {
    fn groups(&self) -> usize {
        match &self.looks_for {
            LooksFor::Pattern(regex) => regex.captures_len() - 1,
            LooksFor::Kinds(_) => 1,
        }
    }

    /// A detector's kinds of things, else 0.
    fn kinds(&self) -> u64 {
        match &self.looks_for {
            LooksFor::Pattern(_) => 0,
            LooksFor::Kinds(kinds) => *kinds,
        }
    }

    /// The place of the group with this name.
    fn group_named(&self, name: &str) -> Option<usize> {
        match &self.looks_for {
            LooksFor::Pattern(regex) => regex.capture_names().position(|known| known == Some(name)),
            LooksFor::Kinds(_) => None,
        }
    }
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
        let shown_slice = &units[shown.clone()];
        if shown_slice.iter().all(|&unit| unit < 0x80) {
            let mut raw = Vec::with_capacity(shown_slice.len());
            raw.extend(shown_slice.iter().map(|&unit| unit as u8));
            // SAFETY: every byte is strictly below 0x80, so it is valid ASCII UTF-8.
            let text = unsafe { String::from_utf8_unchecked(raw) };
            let bytes = (start - shown.start)..(end - shown.start);
            return Searched {
                text,
                ascii_start: Some(shown.start),
                utf16_at: Vec::new(),
                bytes,
                begins_text: keeps_edges || shown.start == 0,
                ends_text: keeps_edges || shown.end == units.len(),
            };
        }
        let text = String::from_utf16_lossy(shown_slice);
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
            ascii_start: None,
            utf16_at,
            bytes,
            begins_text: keeps_edges || shown.start == 0,
            ends_text: keeps_edges || shown.end == units.len(),
        }
    }

    fn range(&self, start: usize, end: usize) -> Range {
        if let Some(offset) = self.ascii_start {
            return Range {
                location: offset + start,
                length: end - start,
            };
        }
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

fn replace_all(what: &LooksFor, units: &[u16], template: &[u16], matching: usize, range: Range) -> (Vec<u16>, usize) {
    let changes = changes_of(what, units, template, matching, range);
    (string::with_changes(units, &changes), changes.len())
}

/// Each match in `range` with what the template makes of it, in rising order.
fn changes_of(
    what: &LooksFor,
    units: &[u16],
    template: &[u16],
    matching: usize,
    range: Range,
) -> Vec<(Range, Vec<u16>)> {
    let mut changes = Vec::new();
    each_found(what, units, matching, range, |ranges, _| {
        let mut made = Vec::new();
        expand_template(template, units, &ranges, 0, &mut made);
        changes.push((ranges[0], made));
        true
    });
    changes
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

fn make_string(units: &[u16]) -> Id {
    string::hand_out_units(units.to_vec())
}

/// The same for a method call: `visit` gets the ranges of each match, and what a detector found there.
/// The text is read where it lies, so `visit` must run no app code.
fn each_match_of(
    this: Id,
    text: Id,
    matching: usize,
    range: Range,
    visit: impl FnMut(Vec<Range>, Option<Item>) -> bool,
) {
    if let Some(expression) = payload::<Expression>(this) {
        string::with_units(text, |slice| {
            each_found(&expression.looks_for, slice, matching, range, visit);
        });
    }
}

fn each_found(
    looks_for: &LooksFor,
    units: &[u16],
    matching: usize,
    range: Range,
    mut visit: impl FnMut(Vec<Range>, Option<Item>) -> bool,
) {
    let kinds = match looks_for {
        LooksFor::Pattern(regex) => {
            let searched = Searched::new(regex, units, matching, range);
            return each_match(regex, &searched, matching, |ranges| visit(ranges, None));
        }
        LooksFor::Kinds(kinds) => *kinds,
    };
    for (found, item) in detector::find_in(units, kinds, range) {
        if (matching & MATCH_ANCHORED != 0 && found.location != range.location) || !visit(vec![found], Some(item)) {
            return;
        }
    }
}

extern "C" fn init_with_pattern(this: Id, _: Sel, pattern: Id, options: usize, error: *mut Id) -> Id {
    let pattern = string::get(pattern);
    match compile_logged(&pattern, options) {
        Ok(regex) => {
            set_payload(
                this,
                Expression {
                    looks_for: LooksFor::Pattern(Box::new(regex)),
                    pattern,
                    options,
                },
            );
            this
        }
        Err(problem) => {
            if !error.is_null() {
                unsafe {
                    *error = extras::error_autoreleased("NSCocoaErrorDomain", INVALID_PATTERN_ERROR_CODE, &problem)
                };
            }
            0
        }
    }
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let put = |selector, key, value| runtime::send(coder, selector, &[value, string::make(key)]);
    put("encodeObject:forKey:", "NSPattern", pattern_text(this, 0));
    put("encodeInteger:forKey:", "NSOptions", pattern_options(this, 0));
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let class = runtime::class_named("NSString");
    let pattern = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[class, string::make("NSPattern")],
    );
    let options = runtime::send(coder, "decodeIntegerForKey:", &[string::make("NSOptions")]);
    match pattern {
        0 => 0,
        pattern => init_with_pattern(this, 0, pattern, options, std::ptr::null_mut()),
    }
}

/// Two expressions with the same pattern and options, or two detectors for the same kinds, are equal.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let known = |object| runtime::is_kind_of(object, runtime::class_named("NSRegularExpression"));
    if this == other || other == 0 || !known(other) {
        return this == other;
    }
    let told = |object| payload::<Expression>(object).map(|one| (&one.pattern, one.options, one.kinds()));
    told(this) == told(other)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let mut hasher = DefaultHasher::new();
    if let Some(expression) = payload::<Expression>(this) {
        (&expression.pattern, expression.options, expression.kinds()).hash(&mut hasher);
    }
    hasher.finish() as usize
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let class = {
        let state = runtime::lock();
        state.class_name(state.class_of(this))
    };
    let told = match payload::<Expression>(this) {
        Some(expression) => format!("{} {:#x}", expression.pattern, expression.options),
        None => String::new(),
    };
    string::hand_out(&format!("<{class}: {this:#x}> {told}"))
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
    payload::<Expression>(this).map_or(0, |expression| expression.groups())
}

/// Neither class can change, so a copy is the object itself.
extern "C" fn copy_unchanging(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

extern "C" fn number_of_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> usize {
    let mut count = 0;
    each_match_of(this, text, matching, range, |_, _| {
        count += 1;
        true
    });
    count
}

extern "C" fn first_match(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Id {
    let mut result = 0;
    each_match_of(this, text, matching, range, |ranges, item| {
        result = make_result(this, ranges, item);
        false
    });
    result
}

extern "C" fn range_of_first_match(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Range {
    let mut first = NOT_FOUND;
    each_match_of(this, text, matching, range, |ranges, _| {
        first = ranges[0];
        false
    });
    first
}

extern "C" fn matches(this: Id, _: Sel, text: Id, matching: usize, range: Range) -> Id {
    let mut list = Vec::new();
    each_match_of(this, text, matching, range, |ranges, item| {
        list.push(make_result(this, ranges, item));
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
    if let Some(expression) = payload::<Expression>(this) {
        // A copy: the block may change the very text being walked.
        let walked = string::units(text);
        each_found(&expression.looks_for, &walked, matching, range, |ranges, item| {
            invoke(block, make_result(this, ranges, item), 0, &mut stop);
            stop == 0
        });
    }
    if matching & MATCH_REPORT_COMPLETION != 0 && stop == 0 {
        invoke(block, 0, FLAG_COMPLETED, &mut stop);
    }
}

extern "C" fn replacing_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range, template: Id) -> Id {
    match payload::<Expression>(this) {
        Some(expression) => {
            let replaced = string::with_several([text, template], |[source, pattern]| {
                replace_all(&expression.looks_for, source, pattern, matching, range).0
            });
            string::hand_out_units(replaced)
        }
        None => text,
    }
}

/// The same inside an `NSMutableString`; gives the number of matches.
extern "C" fn replace_matches(this: Id, _: Sel, text: Id, matching: usize, range: Range, template: Id) -> usize {
    let Some(expression) = payload::<Expression>(this) else {
        return 0;
    };
    let changes = string::with_several([text, template], |[source, pattern]| {
        changes_of(&expression.looks_for, source, pattern, matching, range)
    });
    if !changes.is_empty() && !string::changed_by_own_method(text, &changes) {
        let updated = string::with_units(text, |source| string::with_changes(source, &changes));
        let replacement = make_string(&updated);
        runtime::send(text, "setString:", &[replacement]);
    }
    changes.len()
}

extern "C" fn replacement_for_result(_: Id, _: Sel, result: Id, text: Id, offset: isize, template: Id) -> Id {
    let mut output = Vec::new();
    string::with_several([template, text], |[pattern, source]| {
        expand_template(pattern, source, ranges_of(result), offset, &mut output);
    });
    string::hand_out_units(output)
}

//! Validated `NSString` formatting and no-copy deallocator initializers.
//!
//! Used by `super::register` and `crate::apple::core_data::core_foundation` (for
//! `CFStringCreateStringWithValidatedFormat` and its `va_list` sibling).
//!
//! Uses `super::{encoding, formatting, get, make_in, set, string_class_for}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: variadic trampolines, `register_methods`, public format validation
//! helpers, specifier parser, and Objective-C initializers.

use super::{encoding, formatting, get, make_in, set, string_class_for};
use crate::apple::core_data::system_version::newer_rules;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const FORMATTING_ERROR_CODE: isize = 2048;

crate::apple_system::libc::variadic!(ios_init_validated_format, 5, ios_init_validated_format_impl);
crate::apple_system::libc::variadic!(
    ios_init_validated_format_locale,
    6,
    ios_init_validated_format_locale_impl
);
crate::apple_system::libc::variadic!(ios_string_validated_format, 5, ios_string_validated_format_impl);
crate::apple_system::libc::variadic!(ios_localized_validated_format, 5, ios_localized_validated_format_impl);

/// Registers validated format methods and no-copy deallocator initializers on `NSString`.
pub(super) fn register_methods(string_class: Class) {
    methods(
        string_class,
        &[
            (
                "initWithBytesNoCopy:length:encoding:deallocator:",
                init_bytes_no_copy_deallocator as usize,
            ),
            (
                "initWithCharactersNoCopy:length:deallocator:",
                init_characters_no_copy_deallocator as usize,
            ),
            (
                "initWithValidatedFormat:validFormatSpecifiers:error:",
                ios_init_validated_format as usize,
            ),
            (
                "initWithValidatedFormat:validFormatSpecifiers:arguments:error:",
                init_validated_format_arguments as usize,
            ),
            (
                "initWithValidatedFormat:validFormatSpecifiers:locale:error:",
                ios_init_validated_format_locale as usize,
            ),
            (
                "initWithValidatedFormat:validFormatSpecifiers:locale:arguments:error:",
                init_validated_format_locale_arguments as usize,
            ),
        ],
    );
    class_methods(
        string_class,
        &[
            (
                "stringWithValidatedFormat:validFormatSpecifiers:error:",
                ios_string_validated_format as usize,
            ),
            (
                "localizedStringWithValidatedFormat:validFormatSpecifiers:error:",
                ios_localized_validated_format as usize,
            ),
        ],
    );
}

/// Validates `format_string` against `valid_specifiers` and formats using `arguments`.
///
/// Mirrors Apple's `CFStringCreateStringWithValidatedFormat`: validation checks the conversion
/// specifiers while ignoring dynamic `*` width/precision modifiers, and formatting reads only
/// from a bounded typed argument table sized to `valid_specifiers` (returning 0/NULL when a
/// dynamic `*` advances past the declared arguments, preventing out-of-bounds reads).
pub(crate) fn validate_and_format(
    format_string: Id,
    valid_specifiers: Id,
    locale: Id,
    arguments: *const u64,
    error_out: *mut Id,
) -> Option<String> {
    let format_text = get(format_string);
    let allowed_text = get(valid_specifiers);
    let Some(expected) = validated_expected_specifiers(&format_text, &allowed_text) else {
        if !error_out.is_null() {
            let error = extras::error(
                "NSCocoaErrorDomain",
                FORMATTING_ERROR_CODE,
                "Format string specifiers do not match validFormatSpecifiers.",
            );
            unsafe { *error_out = error };
        }
        return None;
    };
    let bounded = build_bounded_arguments(&format_text, &expected, arguments);
    let args_pointer = if bounded.is_empty() {
        arguments
    } else {
        bounded.as_ptr()
    };
    let formatted = if locale != 0 {
        formatting::format_in_locale(format_string, args_pointer, locale)
    } else {
        formatting::format_object(format_string, args_pointer)
    };
    Some(formatted)
}

/// One parsed printf-style specifier, with the number written at each of its `*` modifiers, in order.
struct ParsedSpecifier {
    position: Option<usize>,
    spec: String,
    stars: Vec<Option<usize>>,
}

/// Extracts normalized conversion specifiers from a printf-style format string.
fn parse_specifiers(input: &str) -> Option<Vec<ParsedSpecifier>> {
    let bytes = input.as_bytes();
    let mut index = 0;
    let mut found = Vec::new();
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        index += 1;
        if index >= bytes.len() {
            return None;
        }
        if bytes[index] == b'%' {
            index += 1;
            continue;
        }
        let mut position = None;
        let digit_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index > digit_start && index < bytes.len() && bytes[index] == b'$' {
            position = input[digit_start..index].parse::<usize>().ok();
            index += 1;
        } else {
            index = digit_start;
        }
        while index < bytes.len() && matches!(bytes[index], b'-' | b'+' | b' ' | b'#' | b'0' | b'\'') {
            index += 1;
        }
        let mut stars = Vec::new();
        if index < bytes.len() && bytes[index] == b'*' {
            index += 1;
            stars.push(parse_star_position(input, bytes, &mut index));
        } else {
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        if index < bytes.len() && bytes[index] == b'.' {
            index += 1;
            if index < bytes.len() && bytes[index] == b'*' {
                index += 1;
                stars.push(parse_star_position(input, bytes, &mut index));
            } else {
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
            }
        }
        let length_start = index;
        while index < bytes.len() && matches!(bytes[index], b'h' | b'l' | b'q' | b'L' | b'z' | b't' | b'j') {
            index += 1;
        }
        let length_modifier = &input[length_start..index];
        if index >= bytes.len() {
            return None;
        }
        let conversion = bytes[index] as char;
        index += 1;
        if !matches!(
            conversion,
            '@' | 'd'
                | 'D'
                | 'i'
                | 'u'
                | 'U'
                | 'o'
                | 'O'
                | 'x'
                | 'X'
                | 'f'
                | 'F'
                | 'e'
                | 'E'
                | 'g'
                | 'G'
                | 'a'
                | 'A'
                | 'c'
                | 'C'
                | 's'
                | 'S'
                | 'p'
        ) {
            return None;
        }
        found.push(ParsedSpecifier {
            position,
            spec: normalize_specifier(length_modifier, conversion),
            stars,
        });
    }
    Some(found)
}

fn parse_star_position(input: &str, bytes: &[u8], index: &mut usize) -> Option<usize> {
    let start = *index;
    while *index < bytes.len() && bytes[*index].is_ascii_digit() {
        *index += 1;
    }
    if *index > start && *index < bytes.len() && bytes[*index] == b'$' {
        let parsed = input[start..*index].parse::<usize>().ok();
        *index += 1;
        parsed
    } else {
        *index = start;
        None
    }
}

fn normalize_specifier(modifier: &str, conversion: char) -> String {
    let family = match conversion {
        'd' | 'i' | 'D' => 'd',
        'u' | 'U' | 'o' | 'O' | 'x' | 'X' => 'u',
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'a' | 'A' => 'f',
        other => other,
    };
    let normalized_modifier = match modifier {
        "q" => "ll",
        other => other,
    };
    format!("{normalized_modifier}{family}")
}

fn validated_expected_specifiers(format_text: &str, valid_text: &str) -> Option<Vec<String>> {
    let actual = parse_specifiers(format_text)?;
    let expected_raw = parse_specifiers(valid_text)?;
    // A `*` that writes its number may share a declared specifier, so only the others need room of their own.
    let unnumbered = |entry: &ParsedSpecifier| entry.stars.iter().filter(|star| star.is_none()).count();
    let taken: usize = if newer_rules() {
        actual.iter().map(unnumbered).sum()
    } else {
        0
    };
    let needed = actual.len() + taken;
    let furthest = actual
        .iter()
        .flat_map(|entry| entry.stars.iter().copied().flatten())
        .max();
    let (actual, expected_raw) = (with_star_slots(actual), with_star_slots(expected_raw));
    let expected: Vec<String> = expected_raw.into_iter().map(|entry| entry.spec).collect();
    // A number past the declared arguments would read what the caller never passed.
    if needed > expected.len() || furthest.is_some_and(|place| place > expected.len()) {
        return None;
    }
    let mut sequential = 0usize;
    for entry in actual {
        let slot = match entry.position {
            Some(one_based) if one_based >= 1 => one_based - 1,
            Some(_) => return None,
            None => {
                let current = sequential;
                sequential += 1;
                current
            }
        };
        if expected.get(slot).map(String::as_str) != Some(entry.spec.as_str()) {
            return None;
        }
    }
    Some(expected)
}

/// iOS 26 and later count the `int` a `*` takes as a specifier of its own, which must be declared too.
fn with_star_slots(entries: Vec<ParsedSpecifier>) -> Vec<ParsedSpecifier> {
    if !newer_rules() {
        return entries;
    }
    let numbered = entries.iter().any(|entry| entry.stars.iter().any(Option::is_some));
    let mut spread = Vec::with_capacity(entries.len());
    for entry in entries {
        for (index, &written) in entry.stars.iter().enumerate() {
            // Without a number of its own it takes the argument before the value's.
            let before = entry.stars.len() - index;
            let position = written.or_else(|| entry.position.map(|place| place.saturating_sub(before)));
            spread.push(ParsedSpecifier {
                position,
                spec: "d".to_string(),
                stars: Vec::new(),
            });
        }
        spread.push(ParsedSpecifier {
            stars: Vec::new(),
            ..entry
        });
    }
    // Declared specifiers are listed by their arguments, so written numbers put them in order.
    if numbered {
        spread.sort_by_key(|entry| entry.position);
    }
    spread
}

/// Copies only the arguments declared by `expected` into a bounded buffer for `varargs::format`.
///
/// When `format_text` uses dynamic `*` width/precision modifiers, each `*` advances the sequential
/// cursor and only receives an integer value if that slot was declared as an integer in `expected`;
/// out-of-bounds reads yield `0` (`NULL`), preventing uninitialized stack reads.
fn build_bounded_arguments(format_text: &str, expected: &[String], arguments: *const u64) -> Vec<u64> {
    let Some(actual) = parse_specifiers(format_text) else {
        return Vec::new();
    };
    let has_stars = actual.iter().any(|entry| !entry.stars.is_empty());
    if !has_stars || arguments.is_null() {
        return Vec::new();
    }
    let declared: Vec<u64> = (0..expected.len())
        .map(|slot| unsafe { *arguments.add(slot) })
        .collect();
    // With numbers written each argument is read by its number, so the declared ones stay where they are.
    if actual.iter().any(|entry| entry.stars.iter().any(Option::is_some)) {
        return declared;
    }
    let mut output = Vec::with_capacity(declared.len() + 4);
    let mut cursor = 0usize;
    for entry in actual {
        if let Some(one_based) = entry.position {
            cursor = one_based.saturating_sub(1);
        }
        for _ in 0..entry.stars.len() {
            let is_int = expected
                .get(cursor)
                .is_some_and(|spec| spec.ends_with('d') || spec.ends_with('u'));
            output.push(if is_int {
                declared.get(cursor).copied().unwrap_or(0)
            } else {
                0
            });
            cursor += 1;
        }
        let matches_type = expected.get(cursor).map(String::as_str) == Some(entry.spec.as_str());
        output.push(if matches_type {
            declared.get(cursor).copied().unwrap_or(0)
        } else {
            0
        });
        cursor += 1;
    }
    output
}

fn invoke_deallocator(deallocator: usize, buffer: usize, length: usize) {
    if deallocator != 0 {
        let invoke: extern "C" fn(usize, usize, usize) =
            unsafe { std::mem::transmute((*(deallocator as *const BlockHeader)).invoke) };
        invoke(deallocator, buffer, length);
    }
}

extern "C" fn init_bytes_no_copy_deallocator(
    this: Id,
    _: Sel,
    bytes: *const u8,
    length: usize,
    encoding_id: usize,
    deallocator: usize,
) -> Id {
    let slice = if bytes.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length) }
    };
    let decoded = encoding::decode(slice, encoding_id);
    invoke_deallocator(deallocator, bytes as usize, length);
    match decoded {
        Some(units) => {
            set(this, units);
            this
        }
        None => 0,
    }
}

extern "C" fn init_characters_no_copy_deallocator(
    this: Id,
    _: Sel,
    characters: *const u16,
    length: usize,
    deallocator: usize,
) -> Id {
    let units = if characters.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(characters, length) }.to_vec()
    };
    invoke_deallocator(deallocator, characters as usize, length);
    set(this, units);
    this
}

#[no_mangle]
extern "C" fn ios_init_validated_format_impl(
    this: Id,
    _: Sel,
    format: Id,
    valid: Id,
    error_out: *mut Id,
    arguments: *const u64,
) -> Id {
    let Some(text) = validate_and_format(format, valid, 0, arguments, error_out) else {
        return 0;
    };
    set(this, text.encode_utf16().collect());
    this
}

#[no_mangle]
extern "C" fn ios_init_validated_format_locale_impl(
    this: Id,
    _: Sel,
    format: Id,
    valid: Id,
    locale: Id,
    error_out: *mut Id,
    arguments: *const u64,
) -> Id {
    let Some(text) = validate_and_format(format, valid, locale, arguments, error_out) else {
        return 0;
    };
    set(this, text.encode_utf16().collect());
    this
}

#[no_mangle]
extern "C" fn ios_string_validated_format_impl(
    class: Class,
    _: Sel,
    format: Id,
    valid: Id,
    error_out: *mut Id,
    arguments: *const u64,
) -> Id {
    let Some(text) = validate_and_format(format, valid, 0, arguments, error_out) else {
        return 0;
    };
    counted::autorelease(make_in(string_class_for(class), &text))
}

#[no_mangle]
extern "C" fn ios_localized_validated_format_impl(
    class: Class,
    _: Sel,
    format: Id,
    valid: Id,
    error_out: *mut Id,
    arguments: *const u64,
) -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    let Some(text) = validate_and_format(format, valid, locale, arguments, error_out) else {
        return 0;
    };
    counted::autorelease(make_in(string_class_for(class), &text))
}

extern "C" fn init_validated_format_arguments(
    this: Id,
    _: Sel,
    format: Id,
    valid: Id,
    arguments: *const u64,
    error_out: *mut Id,
) -> Id {
    ios_init_validated_format_impl(this, 0, format, valid, error_out, arguments)
}

extern "C" fn init_validated_format_locale_arguments(
    this: Id,
    _: Sel,
    format: Id,
    valid: Id,
    locale: Id,
    arguments: *const u64,
    error_out: *mut Id,
) -> Id {
    ios_init_validated_format_locale_impl(this, 0, format, valid, locale, error_out, arguments)
}

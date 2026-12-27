//! `Scanner` text-parsing state and the `NSScanner` Objective-C stand-in class.
//!
//! Used by `super::register` to define `NSScanner` and exported as `Scanner` for unit tests and
//! callers that parse integers, hexadecimal numbers, floats, strings, or character runs.
//!
//! Uses `super::{character_set, sets}`, `crate::apple::core_data::{numbers, string}`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and skip-set cache, `Scanner` struct and scanning methods,
//! `register`, and Objective-C `NSScanner` methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::character_set::{base_class, make_set, set};
use super::sets::{member_at, Builtin, Set};
use crate::apple::core_data::numbers::decimal::NsDecimal;
use crate::apple::core_data::{collections, language_data, numbers, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

extern "C" {
    fn ldexp(value: f64, exponent: i32) -> f64;
}

const SCANNER_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
const DECIMAL_RADIX: u32 = 10;
const HEX_RADIX: u32 = 16;
const DECIMAL_CLAMP_DIVISOR: i128 = 100;
const HEX_CLAMP_DIVISOR: u128 = 32;

/// Keeps the exact skip-set object passed by callers so `-charactersToBeSkipped` returns it.
static SKIP_OBJECTS: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

/// Scanning state backed by UTF-16 code units; `skip` is skipped before every scan.
pub struct Scanner {
    pub units: Vec<u16>,
    pub location: usize,
    pub skip: Option<Set>,
    pub case_sensitive: bool,
    pub decimal: u16,
    pub locale: Id,
}

impl Scanner {
    /// Creates a scanner positioned at the start of `text`, skipping whitespace and newlines.
    pub fn new(text: &str) -> Scanner {
        Scanner {
            units: text.encode_utf16().collect(),
            location: 0,
            skip: Some(Set::Builtin(Builtin::WhitespaceAndNewline)),
            case_sensitive: false,
            decimal: b'.' as u16,
            locale: 0,
        }
    }

    /// Reports whether skipping ignored characters reaches the end of the text.
    pub fn at_end(&self) -> bool {
        self.skipped() >= self.units.len()
    }

    /// Scans a signed decimal integer; callers clamp it to the requested C integer width.
    pub fn scan_integer(&mut self) -> Option<i128> {
        let mut at = self.skipped();
        let negative = match self.units.get(at) {
            Some(&unit) if unit == b'-' as u16 => {
                at += 1;
                true
            }
            Some(&unit) if unit == b'+' as u16 => {
                at += 1;
                false
            }
            _ => false,
        };
        let end = self.digits(at, DECIMAL_RADIX);
        if end == at {
            return None;
        }
        let mut value: i128 = 0;
        for &unit in &self.units[at..end] {
            let digit = decimal_digit_value(unit).unwrap_or(0) as i128;
            value = (value * 10 + digit).min(i128::MAX / DECIMAL_CLAMP_DIVISOR);
        }
        self.location = end;
        Some(if negative { -value } else { value })
    }

    /// Scans an optional `0x`/`0X`-prefixed hexadecimal unsigned integer.
    pub fn scan_hex(&mut self) -> Option<u128> {
        let mut at = self.skipped();
        let zero_x = self.units.get(at) == Some(&(b'0' as u16))
            && matches!(self.units.get(at + 1), Some(&unit) if unit == b'x' as u16 || unit == b'X' as u16)
            && self.digits(at + 2, HEX_RADIX) > at + 2;
        if zero_x {
            at += 2;
        }
        let end = self.digits(at, HEX_RADIX);
        if end == at {
            return None;
        }
        let mut value: u128 = 0;
        for &unit in &self.units[at..end] {
            let digit = char::from_u32(unit as u32)
                .and_then(|character| character.to_digit(HEX_RADIX))
                .unwrap_or(0) as u128;
            value = (value * 16 + digit).min(u128::MAX / HEX_CLAMP_DIVISOR);
        }
        self.location = end;
        Some(value)
    }

    /// Scans a signed decimal floating-point number with optional fraction and exponent.
    pub fn scan_double(&mut self) -> Option<f64> {
        self.scan_number()?.parse().ok()
    }

    /// Scans the same kind of number, keeping every digit it is written with.
    pub fn scan_decimal(&mut self) -> Option<NsDecimal> {
        let start = self.location;
        if let Some(text) = self.scan_number() {
            let value = NsDecimal::parse(&text, ".");
            if value.is_invalid() {
                self.location = start;
                return None;
            }
            return Some(value);
        }
        // Apple reads a lone sign or point as zero.
        let mut at = self.skipped();
        let first = at;
        at += usize::from(matches!(self.units.get(at), Some(&unit) if unit == b'-' as u16 || unit == b'+' as u16));
        at += usize::from(self.units.get(at) == Some(&self.decimal));
        self.location = if at > first { at } else { start };
        (at > first).then(NsDecimal::default)
    }

    /// Scans a hexadecimal number with an optional fraction and power of two, like `0x1.8p3`; the `0x` must be there.
    pub fn scan_hex_double(&mut self) -> Option<f64> {
        let mut at = self.skipped();
        let letter =
            |at: usize, wanted: u8| matches!(self.units.get(at), Some(&unit) if unit | 0x20 == u16::from(wanted));
        let sign =
            |at: usize| matches!(self.units.get(at), Some(&unit) if unit == u16::from(b'-') || unit == u16::from(b'+'));
        let negative = self.units.get(at) == Some(&u16::from(b'-'));
        at += usize::from(sign(at));
        if self.units.get(at) != Some(&u16::from(b'0')) || !letter(at + 1, b'x') {
            return None;
        }
        at += 2;
        let digit = |unit: &u16| char::from_u32(u32::from(*unit)).and_then(|one| one.to_digit(HEX_RADIX));
        let whole_end = self.digits(at, HEX_RADIX);
        if whole_end == at {
            return None;
        }
        let mut value = 0.0;
        for unit in &self.units[at..whole_end] {
            value = value * f64::from(HEX_RADIX) + f64::from(digit(unit)?);
        }
        let mut end = whole_end;
        if self.units.get(whole_end) == Some(&u16::from(b'.')) {
            end = self.digits(whole_end + 1, HEX_RADIX);
            let mut place = 1.0;
            for unit in &self.units[whole_end + 1..end] {
                place /= f64::from(HEX_RADIX);
                value += place * f64::from(digit(unit)?);
            }
        }
        if letter(end, b'p') {
            let from = end + 1 + usize::from(sign(end + 1));
            let power_end = self.digits(from, DECIMAL_RADIX);
            if power_end > from {
                let text = String::from_utf16_lossy(&self.units[end + 1..power_end]);
                let farthest = if text.starts_with('-') { i32::MIN } else { i32::MAX };
                value = unsafe { ldexp(value, text.parse().unwrap_or(farthest)) };
                end = power_end;
            }
        }
        self.location = end;
        Some(if negative { -value } else { value })
    }

    /// The text of the decimal number at the current position, with "." before its fraction.
    fn scan_number(&mut self) -> Option<String> {
        let start = self.skipped();
        let mut at = start;
        let mut text = String::new();
        if let Some(&unit) = self.units.get(at) {
            if unit == b'-' as u16 || unit == b'+' as u16 {
                text.push(unit as u8 as char);
                at += 1;
            }
        }
        let integer_end = self.digits(at, DECIMAL_RADIX);
        let mut any_digits = integer_end > at;
        text.extend(
            self.units[at..integer_end]
                .iter()
                .filter_map(|&unit| decimal_digit_char(unit)),
        );
        at = integer_end;
        if self.units.get(at) == Some(&self.decimal) {
            let fraction_end = self.digits(at + 1, DECIMAL_RADIX);
            if fraction_end > at + 1 || any_digits {
                text.push('.');
                text.extend(
                    self.units[at + 1..fraction_end]
                        .iter()
                        .filter_map(|&unit| decimal_digit_char(unit)),
                );
                any_digits |= fraction_end > at + 1;
                at = fraction_end;
            }
        }
        if !any_digits {
            return None;
        }
        if matches!(self.units.get(at), Some(&unit) if unit == b'e' as u16 || unit == b'E' as u16) {
            let mut exponent_at = at + 1;
            let mut exponent = String::from("e");
            if let Some(&unit) = self.units.get(exponent_at) {
                if unit == b'-' as u16 || unit == b'+' as u16 {
                    exponent.push(unit as u8 as char);
                    exponent_at += 1;
                }
            }
            let end = self.digits(exponent_at, DECIMAL_RADIX);
            if end > exponent_at {
                exponent.extend(
                    self.units[exponent_at..end]
                        .iter()
                        .filter_map(|&unit| decimal_digit_char(unit)),
                );
                text.push_str(&exponent);
                at = end;
            }
        }
        self.location = at;
        Some(text)
    }

    /// Scans `wanted` at the current position (honouring `case_sensitive`).
    pub fn scan_string(&mut self, wanted: &str) -> Option<String> {
        let wanted_units: Vec<u16> = wanted.encode_utf16().collect();
        let at = self.skipped();
        if wanted_units.is_empty() || !self.matches_at(at, &wanted_units) {
            return None;
        }
        self.location = at + wanted_units.len();
        Some(String::from_utf16_lossy(&self.units[at..self.location]))
    }

    /// Scans text up to (but not including) `stop`, or until the end if `stop` is absent.
    pub fn scan_up_to_string(&mut self, stop: &str) -> Option<String> {
        let stop_units: Vec<u16> = stop.encode_utf16().collect();
        let start = self.skipped();
        let mut at = start;
        while at < self.units.len() && (stop_units.is_empty() || !self.matches_at(at, &stop_units)) {
            at += 1;
        }
        if at == start {
            return None;
        }
        self.location = at;
        Some(String::from_utf16_lossy(&self.units[start..at]))
    }

    /// Scans a run of characters inside (`inside == true`) or outside (`inside == false`) `character_set`.
    pub fn scan_characters(&mut self, character_set: &Set, inside: bool) -> Option<String> {
        let start = self.skipped();
        let mut at = start;
        while at < self.units.len() {
            let (member, width) = member_at(character_set, &self.units, at);
            if member != inside {
                break;
            }
            at += width;
        }
        if at == start {
            return None;
        }
        self.location = at;
        Some(String::from_utf16_lossy(&self.units[start..at]))
    }

    fn skipped(&self) -> usize {
        let mut at = self.location.min(self.units.len());
        if let Some(skip) = &self.skip {
            while at < self.units.len() && skip.contains_unit(self.units[at]) {
                at += 1;
            }
        }
        at
    }

    fn digits(&self, mut at: usize, radix: u32) -> usize {
        while at < self.units.len() {
            let valid = if radix == DECIMAL_RADIX {
                decimal_digit_value(self.units[at]).is_some()
            } else {
                char::from_u32(self.units[at] as u32)
                    .and_then(|character| character.to_digit(radix))
                    .is_some()
            };
            if !valid {
                break;
            }
            at += 1;
        }
        at
    }

    fn matches_at(&self, at: usize, wanted: &[u16]) -> bool {
        if at + wanted.len() > self.units.len() {
            return false;
        }
        let here = &self.units[at..at + wanted.len()];
        if self.case_sensitive {
            here == wanted
        } else {
            String::from_utf16_lossy(here).to_lowercase() == String::from_utf16_lossy(wanted).to_lowercase()
        }
    }
}

pub(super) fn register() {
    let scanner_class = define_class("NSScanner", "NSObject", SCANNER_INSTANCE_SIZE);
    class_methods(
        scanner_class,
        &[
            ("scannerWithString:", scanner_with_string as usize),
            ("localizedScannerWithString:", scanner_localized_with_string as usize),
        ],
    );
    methods(
        scanner_class,
        &[
            ("initWithString:", scanner_init_with_string as usize),
            ("string", scanner_string as usize),
            ("scanLocation", scanner_location as usize),
            ("setScanLocation:", scanner_set_location as usize),
            ("isAtEnd", scanner_at_end as usize),
            ("caseSensitive", scanner_case_sensitive as usize),
            ("setCaseSensitive:", scanner_set_case_sensitive as usize),
            ("charactersToBeSkipped", scanner_skipped as usize),
            ("setCharactersToBeSkipped:", scanner_set_skipped as usize),
            ("locale", scanner_locale as usize),
            ("setLocale:", scanner_set_locale as usize),
            ("scanInt:", scanner_scan_int as usize),
            ("scanInteger:", scanner_scan_long_long as usize),
            ("scanLongLong:", scanner_scan_long_long as usize),
            ("scanUnsignedLongLong:", scanner_scan_unsigned_long_long as usize),
            ("scanHexInt:", scanner_scan_hex_int as usize),
            ("scanHexLongLong:", scanner_scan_hex_long_long as usize),
            ("scanFloat:", scanner_scan_float as usize),
            ("scanDouble:", scanner_scan_double as usize),
            ("scanDecimal:", scanner_scan_decimal as usize),
            ("scanHexFloat:", scanner_scan_hex_float as usize),
            ("scanHexDouble:", scanner_scan_hex_double as usize),
            ("scanString:intoString:", scanner_scan_string as usize),
            ("scanUpToString:intoString:", scanner_scan_up_to_string as usize),
            ("scanCharactersFromSet:intoString:", scanner_scan_characters as usize),
            (
                "scanUpToCharactersFromSet:intoString:",
                scanner_scan_up_to_characters as usize,
            ),
            ("copyWithZone:", scanner_copy as usize),
        ],
    );
}

/// Returns mutable access to an `NSScanner`'s `{ isa, *mut Scanner }` storage.
fn scanner(this: Id) -> &'static mut Scanner {
    unsafe {
        let slot = (this + PAYLOAD_OFFSET) as *mut *mut Scanner;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Scanner::new("")));
        }
        &mut **slot
    }
}

extern "C" fn scanner_init_with_string(this: Id, _: Sel, text: Id) -> Id {
    unsafe {
        *((this + PAYLOAD_OFFSET) as *mut *mut Scanner) = Box::into_raw(Box::new(Scanner::new(&string::get(text))))
    };
    this
}

extern "C" fn scanner_with_string(class: Class, selector: Sel, text: Id) -> Id {
    scanner_init_with_string(runtime::alloc_instance(class), selector, text)
}

extern "C" fn scanner_localized_with_string(class: Class, selector: Sel, text: Id) -> Id {
    let object = scanner_with_string(class, selector, text);
    let current = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    scanner_set_locale(object, 0, current);
    object
}

extern "C" fn scanner_string(this: Id, _: Sel) -> Id {
    string::make(&String::from_utf16_lossy(&scanner(this).units))
}

extern "C" fn scanner_location(this: Id, _: Sel) -> usize {
    scanner(this).location
}

extern "C" fn scanner_set_location(this: Id, _: Sel, location: usize) {
    let state = scanner(this);
    if location > state.units.len() {
        crate::log!(
            "NSScanner setScanLocation: {location} is past the end ({}); NSRangeException on iOS",
            state.units.len()
        );
    }
    state.location = location.min(state.units.len());
}

extern "C" fn scanner_at_end(this: Id, _: Sel) -> bool {
    scanner(this).at_end()
}

extern "C" fn scanner_case_sensitive(this: Id, _: Sel) -> bool {
    scanner(this).case_sensitive
}

extern "C" fn scanner_set_case_sensitive(this: Id, _: Sel, value: u8) {
    scanner(this).case_sensitive = value != 0;
}

extern "C" fn scanner_skipped(this: Id, _: Sel) -> Id {
    if let Some(&object) = SKIP_OBJECTS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|objects| objects.get(&this))
    {
        return object;
    }
    match &scanner(this).skip {
        Some(skip_set) => make_set(base_class(), skip_set.clone()),
        None => 0,
    }
}

extern "C" fn scanner_set_skipped(this: Id, _: Sel, characters: Id) {
    scanner(this).skip = if characters == 0 { None } else { Some(set(characters)) };
    SKIP_OBJECTS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(this, characters);
}

extern "C" fn scanner_locale(this: Id, _: Sel) -> Id {
    scanner(this).locale
}

extern "C" fn scanner_set_locale(this: Id, _: Sel, locale: Id) {
    let state = scanner(this);
    state.locale = locale;
    if locale == 0 {
        state.decimal = b'.' as u16;
        return;
    }
    let decimal = if collections::is_dictionary(locale) {
        let found = match collections::dictionary_named(locale, "NSDecimalSeparator") {
            0 => collections::dictionary_named(locale, "kCFLocaleDecimalSeparatorKey"),
            value => value,
        };
        if found == 0 {
            ".".to_string()
        } else {
            string::get(found)
        }
    } else {
        let identifier = string::get(runtime::send(locale, "localeIdentifier", &[]));
        numbers::locale_info(&identifier).decimal
    };
    state.decimal = decimal.encode_utf16().next().unwrap_or(b'.' as u16);
}

fn decimal_digit_char(unit: u16) -> Option<char> {
    char::from_u32(unit as u32).and_then(language_data::numbers::unicode_digit_to_ascii)
}

fn decimal_digit_value(unit: u16) -> Option<u32> {
    decimal_digit_char(unit).map(|character| u32::from(character as u8 - b'0'))
}

fn store<T>(target: *mut T, value: T) {
    if !target.is_null() {
        unsafe { target.write_unaligned(value) };
    }
}

extern "C" fn scanner_scan_int(this: Id, _: Sel, result: *mut i32) -> bool {
    scanner(this)
        .scan_integer()
        .map(|value| store(result, value.clamp(i32::MIN as i128, i32::MAX as i128) as i32))
        .is_some()
}

extern "C" fn scanner_scan_long_long(this: Id, _: Sel, result: *mut i64) -> bool {
    scanner(this)
        .scan_integer()
        .map(|value| store(result, value.clamp(i64::MIN as i128, i64::MAX as i128) as i64))
        .is_some()
}

extern "C" fn scanner_scan_unsigned_long_long(this: Id, _: Sel, result: *mut u64) -> bool {
    scanner(this)
        .scan_integer()
        .map(|value| store(result, value.clamp(0, u64::MAX as i128) as u64))
        .is_some()
}

extern "C" fn scanner_scan_hex_int(this: Id, _: Sel, result: *mut u32) -> bool {
    scanner(this)
        .scan_hex()
        .map(|value| store(result, value.min(u32::MAX as u128) as u32))
        .is_some()
}

extern "C" fn scanner_scan_hex_long_long(this: Id, _: Sel, result: *mut u64) -> bool {
    scanner(this)
        .scan_hex()
        .map(|value| store(result, value.min(u64::MAX as u128) as u64))
        .is_some()
}

extern "C" fn scanner_scan_float(this: Id, _: Sel, result: *mut f32) -> bool {
    scanner(this)
        .scan_double()
        .map(|value| store(result, value as f32))
        .is_some()
}

extern "C" fn scanner_scan_double(this: Id, _: Sel, result: *mut f64) -> bool {
    scanner(this).scan_double().map(|value| store(result, value)).is_some()
}

extern "C" fn scanner_scan_decimal(this: Id, _: Sel, result: *mut NsDecimal) -> bool {
    scanner(this).scan_decimal().map(|value| store(result, value)).is_some()
}

extern "C" fn scanner_scan_hex_float(this: Id, _: Sel, result: *mut f32) -> bool {
    scanner(this)
        .scan_hex_double()
        .map(|value| store(result, value as f32))
        .is_some()
}

extern "C" fn scanner_scan_hex_double(this: Id, _: Sel, result: *mut f64) -> bool {
    scanner(this)
        .scan_hex_double()
        .map(|value| store(result, value))
        .is_some()
}

fn give_text(result: *mut Id, text: Option<String>) -> bool {
    match text {
        Some(found) => {
            store(result, string::make(&found));
            true
        }
        None => false,
    }
}

extern "C" fn scanner_scan_string(this: Id, _: Sel, wanted: Id, result: *mut Id) -> bool {
    let text = scanner(this).scan_string(&string::get(wanted));
    give_text(result, text)
}

extern "C" fn scanner_scan_up_to_string(this: Id, _: Sel, stop: Id, result: *mut Id) -> bool {
    let text = scanner(this).scan_up_to_string(&string::get(stop));
    give_text(result, text)
}

extern "C" fn scanner_scan_characters(this: Id, _: Sel, characters: Id, result: *mut Id) -> bool {
    let text = scanner(this).scan_characters(&set(characters), true);
    give_text(result, text)
}

extern "C" fn scanner_scan_up_to_characters(this: Id, _: Sel, characters: Id, result: *mut Id) -> bool {
    let text = scanner(this).scan_characters(&set(characters), false);
    give_text(result, text)
}

extern "C" fn scanner_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let source = scanner(this);
    let copy = runtime::alloc_instance(runtime::class_named("NSScanner"));
    let target = scanner(copy);
    target.units = source.units.clone();
    target.location = source.location;
    target.skip = source.skip.clone();
    target.case_sensitive = source.case_sensitive;
    target.decimal = source.decimal;
    target.locale = source.locale;
    copy
}

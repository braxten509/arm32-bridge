//! Foundation `NSMeasurementFormatter` for formatting `NSMeasurement` and `NSUnit` values.
//!
//! Supports locale conversion, natural scaling, unit styles, companion `NSNumberFormatter`
//! settings, and Unicode CLDR localized unit names, plural forms, and spacing (`unit_names.tsv`).
//!
//! Used by `super::register`. Uses `super::locale`, `super::units`, `crate::apple::core_data::{
//! collections, string}`, `crate::apple::shared::{counted, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: option and style constants, `register`, property accessors and coding,
//! formatting entry points, locale/natural-scale unit selection, and CLDR unit table lookup.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::locale::{locale_identifier, split_identifier};
use super::units::{is_kind, send_for_double};
use crate::apple::core_data::string::plural_rules;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const UNIT_NAMES_TABLE: &str = include_str!("unit_names.tsv");

const INSTANCE_SIZE: usize = 8;

/// `NSMeasurementFormatterUnitOptions`.
const PROVIDED_UNIT: usize = 1 << 0;
const NATURAL_SCALE: usize = 1 << 1;
const TEMPERATURE_WITHOUT_UNIT: usize = 1 << 2;

/// The unit table's name for Chinese as written in Taiwan, Hong Kong and Macao.
const TRADITIONAL_CHINESE: &str = "zh-Hant";

/// `NSFormattingUnitStyle`.
const STYLE_SHORT: isize = 1;
const STYLE_MEDIUM: isize = 2;
const STYLE_LONG: isize = 3;

const DECIMAL_STYLE: usize = 1;

const UNIT_OPTIONS_KEY: &str = "measurementFormatterUnitOptions";
const UNIT_STYLE_KEY: &str = "measurementFormatterUnitStyle";
const LOCALE_KEY: &str = "measurementFormatterLocale";
const NUMBER_FORMATTER_KEY: &str = "measurementFormatterNumberFormatter";
const CUSTOM_NUMBER_FORMATTER_KEY: &str = "measurementFormatterHasCustomNumber";

/// Registers `NSMeasurementFormatter` as a subclass of `NSFormatter`.
pub(super) fn register() {
    let class = define_class("NSMeasurementFormatter", "NSFormatter", INSTANCE_SIZE);
    class_methods(class, &[("supportsSecureCoding", supports_secure_coding as usize)]);
    methods(
        class,
        &[
            ("init", init as usize),
            ("unitOptions", unit_options as usize),
            ("setUnitOptions:", set_unit_options as usize),
            ("unitStyle", unit_style as usize),
            ("setUnitStyle:", set_unit_style as usize),
            ("locale", locale as usize),
            ("setLocale:", set_locale as usize),
            ("numberFormatter", number_formatter as usize),
            ("setNumberFormatter:", set_number_formatter as usize),
            ("stringFromMeasurement:", string_from_measurement as usize),
            ("stringFromUnit:", string_from_unit as usize),
            ("stringForObjectValue:", string_for_object_value as usize),
            ("copyWithZone:", copy_with_zone as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, UNIT_OPTIONS_KEY, 0);
    property_set(this, UNIT_STYLE_KEY, STYLE_MEDIUM as u64);
    this
}

extern "C" fn unit_options(this: Id, _: Sel) -> usize {
    property_get(this, UNIT_OPTIONS_KEY).unwrap_or(0) as usize
}

extern "C" fn set_unit_options(this: Id, _: Sel, options: usize) {
    property_set(this, UNIT_OPTIONS_KEY, options as u64);
}

extern "C" fn unit_style(this: Id, _: Sel) -> isize {
    property_get(this, UNIT_STYLE_KEY).map_or(STYLE_MEDIUM, |value| value as isize)
}

extern "C" fn set_unit_style(this: Id, _: Sel, style: isize) {
    let valid = match style {
        STYLE_SHORT | STYLE_MEDIUM | STYLE_LONG => style,
        _ => STYLE_MEDIUM,
    };
    property_set(this, UNIT_STYLE_KEY, valid as u64);
}

extern "C" fn locale(this: Id, _: Sel) -> Id {
    match property_get(this, LOCALE_KEY).unwrap_or(0) as Id {
        0 => runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]),
        stored => stored,
    }
}

extern "C" fn set_locale(this: Id, _: Sel, new_locale: Id) {
    let copied = if new_locale == 0 {
        0
    } else {
        runtime::send(new_locale, "copy", &[])
    };
    property_set_object(this, LOCALE_KEY, copied);
    counted::release_extra_copy(copied);
    if property_get(this, CUSTOM_NUMBER_FORMATTER_KEY).unwrap_or(0) == 0 {
        if let Some(existing) = property_get(this, NUMBER_FORMATTER_KEY).filter(|&value| value != 0) {
            runtime::send(existing as Id, "setLocale:", &[locale(this, 0 as Sel)]);
        }
    }
}

extern "C" fn number_formatter(this: Id, _: Sel) -> Id {
    if let Some(existing) = property_get(this, NUMBER_FORMATTER_KEY).filter(|&value| value != 0) {
        return existing as Id;
    }
    let allocated = runtime::send(runtime::class_named("NSNumberFormatter"), "alloc", &[]);
    let created = runtime::send(allocated, "init", &[]);
    runtime::send(created, "setNumberStyle:", &[DECIMAL_STYLE]);
    runtime::send(created, "setLocale:", &[locale(this, 0 as Sel)]);
    property_set_object(this, NUMBER_FORMATTER_KEY, created);
    counted::release(created);
    created
}

extern "C" fn set_number_formatter(this: Id, _: Sel, formatter: Id) {
    if formatter == 0 {
        property_set_object(this, NUMBER_FORMATTER_KEY, 0);
        property_set(this, CUSTOM_NUMBER_FORMATTER_KEY, 0);
        return;
    }
    let copied = if runtime::responds(formatter, "copyWithZone:") {
        runtime::send(formatter, "copy", &[])
    } else {
        counted::keep(formatter);
        formatter
    };
    property_set_object(this, NUMBER_FORMATTER_KEY, copied);
    counted::release(copied);
    property_set(this, CUSTOM_NUMBER_FORMATTER_KEY, 1);
}

extern "C" fn copy_with_zone(this: Id, selector: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copied = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    set_unit_options(copied, selector, unit_options(this, selector));
    set_unit_style(copied, selector, unit_style(this, selector));
    if let Some(stored_locale) = property_get(this, LOCALE_KEY).filter(|&value| value != 0) {
        set_locale(copied, selector, stored_locale as Id);
    }
    if property_get(this, CUSTOM_NUMBER_FORMATTER_KEY).unwrap_or(0) != 0 {
        set_number_formatter(copied, selector, number_formatter(this, selector));
    }
    copied
}

extern "C" fn encode_with_coder(this: Id, selector: Sel, coder: Id) {
    runtime::send(
        coder,
        "encodeInteger:forKey:",
        &[unit_options(this, selector), text("NS.unitOptions")],
    );
    runtime::send(
        coder,
        "encodeInteger:forKey:",
        &[unit_style(this, selector) as usize, text("NS.unitStyle")],
    );
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[locale(this, selector), text("NS.locale")],
    );
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[number_formatter(this, selector), text("NS.numberFormatter")],
    );
}

extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    init(this, selector);
    let options = runtime::send(coder, "decodeIntegerForKey:", &[text("NS.unitOptions")]);
    set_unit_options(this, selector, options);
    let style = runtime::send(coder, "decodeIntegerForKey:", &[text("NS.unitStyle")]) as isize;
    if style != 0 {
        set_unit_style(this, selector, style);
    }
    let decoded_locale = runtime::send(coder, "decodeObjectForKey:", &[text("NS.locale")]);
    if decoded_locale != 0 {
        set_locale(this, selector, decoded_locale);
    }
    let decoded_formatter = runtime::send(coder, "decodeObjectForKey:", &[text("NS.numberFormatter")]);
    if decoded_formatter != 0 {
        set_number_formatter(this, selector, decoded_formatter);
    }
    this
}

// ----- Formatting -----

extern "C" fn string_for_object_value(this: Id, selector: Sel, object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    if is_kind(object, "NSMeasurement") {
        return string_from_measurement(this, selector, object);
    }
    if is_kind(object, "NSUnit") {
        return string_from_unit(this, selector, object);
    }
    0
}

extern "C" fn string_from_unit(this: Id, selector: Sel, unit: Id) -> Id {
    if unit == 0 {
        return text("");
    }
    let style = unit_style(this, selector);
    let active_locale = locale(this, selector);
    let language = language_for_locale(active_locale);
    let symbol = string::get(runtime::send(unit, "symbol", &[]));
    let key = unit_lookup_key(unit, &symbol);
    let formatted = format_standalone_unit(&key, &symbol, &language, style);
    text(&formatted)
}

extern "C" fn string_from_measurement(this: Id, selector: Sel, measurement: Id) -> Id {
    if measurement == 0 {
        return text("");
    }
    let options = unit_options(this, selector);
    let style = unit_style(this, selector);
    let active_locale = locale(this, selector);
    let language = language_for_locale(active_locale);
    let chosen = select_display_measurement(measurement, options, active_locale);
    let value = send_for_double(chosen, "doubleValue");
    let unit = runtime::send(chosen, "unit", &[]);
    let number = collections::number_float(value);
    let formatted_number = runtime::send(number_formatter(this, selector), "stringFromNumber:", &[number]);
    let number_text = if formatted_number == 0 {
        format!("{value}")
    } else {
        string::get(formatted_number)
    };
    let symbol = if unit == 0 {
        String::new()
    } else {
        string::get(runtime::send(unit, "symbol", &[]))
    };
    let is_temperature = unit != 0 && is_kind(unit, "NSUnitTemperature");
    if is_temperature && (options & TEMPERATURE_WITHOUT_UNIT) != 0 {
        let joined = format_with_cldr("temp-generic", "°", &language, style, value, &number_text);
        return text(&joined);
    }
    let key = unit_lookup_key(unit, &symbol);
    let joined = format_with_cldr(&key, &symbol, &language, style, value, &number_text);
    text(&joined)
}

// ----- Locale & natural-scale conversion -----

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeasurementSystem {
    Metric,
    UnitedStates,
    UnitedKingdom,
}

fn system_for_locale(active_locale: Id) -> MeasurementSystem {
    let identifier = locale_identifier(active_locale);
    let (_, country, _) = split_identifier(&identifier);
    match country.as_str() {
        "US" | "LR" | "MM" => MeasurementSystem::UnitedStates,
        "GB" => MeasurementSystem::UnitedKingdom,
        _ => MeasurementSystem::Metric,
    }
}

fn select_display_measurement(measurement: Id, options: usize, active_locale: Id) -> Id {
    let unit = runtime::send(measurement, "unit", &[]);
    if unit == 0 || !is_kind(unit, "NSDimension") {
        return measurement;
    }
    let provided = (options & PROVIDED_UNIT) != 0;
    let natural = (options & NATURAL_SCALE) != 0;
    if provided && !natural {
        return measurement;
    }
    let system = system_for_locale(active_locale);
    let target_unit = if provided && natural {
        natural_scale_same_family(measurement, unit)
    } else {
        locale_unit_for(measurement, unit, system, natural)
    };
    match target_unit {
        Some(target) if target != 0 => runtime::send(measurement, "measurementByConvertingToUnit:", &[target]),
        _ => measurement,
    }
}

fn named_unit(class_name: &str, property: &str) -> Id {
    let class = runtime::class_named(class_name);
    if class == 0 {
        return 0;
    }
    runtime::send(class, property, &[])
}

fn base_amount(measurement: Id, unit: Id) -> f64 {
    let base = runtime::send(runtime::send(unit, "class", &[]), "baseUnit", &[]);
    if base == 0 {
        return send_for_double(measurement, "doubleValue");
    }
    let converted = runtime::send(measurement, "measurementByConvertingToUnit:", &[base]);
    send_for_double(converted, "doubleValue")
}

fn locale_unit_for(measurement: Id, unit: Id, system: MeasurementSystem, natural: bool) -> Option<Id> {
    let magnitude = base_amount(measurement, unit).abs();
    if is_kind(unit, "NSUnitTemperature") {
        return Some(match system {
            MeasurementSystem::UnitedStates => named_unit("NSUnitTemperature", "fahrenheit"),
            _ => named_unit("NSUnitTemperature", "celsius"),
        });
    }
    if is_kind(unit, "NSUnitLength") {
        return Some(match system {
            MeasurementSystem::UnitedStates | MeasurementSystem::UnitedKingdom => {
                if magnitude >= 1609.34 {
                    named_unit("NSUnitLength", "miles")
                } else if !natural || magnitude >= 0.3048 {
                    named_unit("NSUnitLength", "feet")
                } else {
                    named_unit("NSUnitLength", "inches")
                }
            }
            MeasurementSystem::Metric => {
                if magnitude >= 1000.0 {
                    named_unit("NSUnitLength", "kilometers")
                } else if !natural || magnitude >= 1.0 {
                    named_unit("NSUnitLength", "meters")
                } else if magnitude >= 0.01 {
                    named_unit("NSUnitLength", "centimeters")
                } else {
                    named_unit("NSUnitLength", "millimeters")
                }
            }
        });
    }
    if is_kind(unit, "NSUnitMass") {
        return Some(match system {
            MeasurementSystem::UnitedStates => {
                if !natural || magnitude >= 0.453592 {
                    named_unit("NSUnitMass", "pounds")
                } else {
                    named_unit("NSUnitMass", "ounces")
                }
            }
            _ => {
                if !natural || magnitude >= 1.0 {
                    named_unit("NSUnitMass", "kilograms")
                } else {
                    named_unit("NSUnitMass", "grams")
                }
            }
        });
    }
    if is_kind(unit, "NSUnitSpeed") {
        return Some(match system {
            MeasurementSystem::UnitedStates | MeasurementSystem::UnitedKingdom => {
                named_unit("NSUnitSpeed", "milesPerHour")
            }
            MeasurementSystem::Metric => named_unit("NSUnitSpeed", "kilometersPerHour"),
        });
    }
    if is_kind(unit, "NSUnitVolume") {
        return Some(match system {
            MeasurementSystem::UnitedStates => {
                if magnitude >= 3.78541 {
                    named_unit("NSUnitVolume", "gallons")
                } else if !natural || magnitude >= 0.24 {
                    named_unit("NSUnitVolume", "cups")
                } else {
                    named_unit("NSUnitVolume", "fluidOunces")
                }
            }
            _ => {
                if !natural || magnitude >= 1.0 {
                    named_unit("NSUnitVolume", "liters")
                } else {
                    named_unit("NSUnitVolume", "milliliters")
                }
            }
        });
    }
    if is_kind(unit, "NSUnitDuration") && natural {
        return natural_duration(magnitude);
    }
    None
}

fn natural_scale_same_family(measurement: Id, unit: Id) -> Option<Id> {
    let magnitude = base_amount(measurement, unit).abs();
    if is_kind(unit, "NSUnitLength") {
        return Some(if magnitude >= 1000.0 {
            named_unit("NSUnitLength", "kilometers")
        } else if magnitude >= 1.0 {
            named_unit("NSUnitLength", "meters")
        } else if magnitude >= 0.01 {
            named_unit("NSUnitLength", "centimeters")
        } else {
            named_unit("NSUnitLength", "millimeters")
        });
    }
    if is_kind(unit, "NSUnitMass") {
        return Some(if magnitude >= 1.0 {
            named_unit("NSUnitMass", "kilograms")
        } else {
            named_unit("NSUnitMass", "grams")
        });
    }
    if is_kind(unit, "NSUnitDuration") {
        return natural_duration(magnitude);
    }
    None
}

fn natural_duration(seconds: f64) -> Option<Id> {
    Some(if seconds >= 3600.0 {
        named_unit("NSUnitDuration", "hours")
    } else if seconds >= 60.0 {
        named_unit("NSUnitDuration", "minutes")
    } else {
        named_unit("NSUnitDuration", "seconds")
    })
}

// ----- Unicode CLDR unit names, plural templates, and spacing -----

struct UnitRow {
    display_name: &'static str,
    templates: &'static str,
}

type UnitTable = HashMap<&'static str, HashMap<&'static str, [Option<UnitRow>; 3]>>;

fn style_index(code: char) -> Option<usize> {
    match code {
        'S' => Some(0),
        'M' => Some(1),
        'L' => Some(2),
        _ => None,
    }
}

fn unit_table() -> &'static UnitTable {
    static TABLE: OnceLock<UnitTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map: UnitTable = HashMap::new();
        for line in UNIT_NAMES_TABLE.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut columns = line.split('\t');
            let (Some(unit_key), Some(language), Some(style), Some(display_name), Some(templates)) = (
                columns.next(),
                columns.next(),
                columns.next(),
                columns.next(),
                columns.next(),
            ) else {
                continue;
            };
            if let Some(slot) = style.chars().next().and_then(style_index) {
                let entry = map
                    .entry(unit_key)
                    .or_default()
                    .entry(language)
                    .or_insert([None, None, None]);
                entry[slot] = Some(UnitRow {
                    display_name,
                    templates,
                });
            }
        }
        map
    })
}

fn language_for_locale(active_locale: Id) -> String {
    language_for_identifier(&locale_identifier(active_locale))
}

fn language_for_identifier(identifier: &str) -> String {
    let (language, country, _) = split_identifier(identifier);
    let traditional =
        identifier.contains("Hant") || (matches!(country.as_str(), "TW" | "HK" | "MO") && !identifier.contains("Hans"));
    match language.as_str() {
        "" => "en".to_string(),
        "no" => "nb".to_string(),
        "zh" if traditional => TRADITIONAL_CHINESE.to_string(),
        "pt" if !matches!(country.as_str(), "" | "BR") => "pt-PT".to_string(),
        other => other.to_string(),
    }
}

fn style_slot(style: isize) -> usize {
    match style {
        STYLE_SHORT => 0,
        STYLE_LONG => 2,
        _ => 1,
    }
}

fn unit_lookup_key(unit: Id, symbol: &str) -> String {
    if symbol == "g" && unit != 0 && is_kind(unit, "NSUnitAcceleration") {
        return "g-force".to_string();
    }
    match symbol {
        "sec" => "s".to_string(),
        "kcal" => "kCal".to_string(),
        other => other.to_string(),
    }
}

fn lookup_row(unit_key: &str, language: &str, style: isize) -> Option<&'static UnitRow> {
    let by_language = unit_table().get(unit_key)?;
    let slot = style_slot(style);
    let base = language.split('-').next().unwrap_or(language);
    [language, base, "en"]
        .iter()
        .find_map(|known| by_language.get::<str>(known).and_then(|styles| styles[slot].as_ref()))
}

fn pick_template(templates: &'static str, category: &str) -> &'static str {
    let mut fallback = "";
    for entry in templates.split('|') {
        if let Some((key, pattern)) = entry.split_once('=') {
            if key == category {
                return pattern;
            }
            if key == "other" {
                fallback = pattern;
            }
        }
    }
    fallback
}

/// `template` without the spaces between the number and Chinese or Japanese letters, which Apple leaves out;
/// Latin units like `km` keep theirs.
fn closed_up(template: &str) -> String {
    let Some((before, after)) = template.split_once("{0}") else {
        return template.to_string();
    };
    let written_wide = |letter: Option<char>| letter.is_some_and(|letter| letter >= '\u{2E80}');
    let start = before.trim_end();
    let end = after.trim_start();
    let before = if written_wide(start.chars().next_back()) {
        start
    } else {
        before
    };
    let after = if written_wide(end.chars().next()) { end } else { after };
    format!("{before}{{0}}{after}")
}

fn format_with_cldr(
    unit_key: &str,
    fallback_symbol: &str,
    language: &str,
    style: isize,
    value: f64,
    number_text: &str,
) -> String {
    if let Some(row) = lookup_row(unit_key, language, style) {
        // European Portuguese counts as English does, not as Brazilian Portuguese.
        let category = match language {
            "pt-PT" => plural_rules::category("en", value),
            _ => plural_rules::category(language.split('-').next().unwrap_or(language), value),
        };
        let template = pick_template(row.templates, category);
        if !template.is_empty() {
            if matches!(language, "ja" | TRADITIONAL_CHINESE) {
                return closed_up(template).replace("{0}", number_text);
            }
            return template.replace("{0}", number_text);
        }
    }
    join_fallback(number_text, fallback_symbol, style)
}

fn format_standalone_unit(unit_key: &str, fallback_symbol: &str, language: &str, style: isize) -> String {
    if let Some(row) = lookup_row(unit_key, language, style) {
        if style == STYLE_LONG {
            if !row.display_name.is_empty() {
                return row.display_name.to_string();
            }
        } else {
            let other = pick_template(row.templates, "other");
            let stripped = other.replace("{0}", "").trim().to_string();
            if !stripped.is_empty() {
                return stripped;
            }
        }
    }
    fallback_symbol.to_string()
}

/// Formats `number_text` with a CLDR unit template (`style`: 1=short, 2=medium, 3=long).
pub(crate) fn format_unit_value(
    unit_key: &str,
    fallback_symbol: &str,
    locale_id: &str,
    style: isize,
    value: f64,
    number_text: &str,
) -> String {
    let language = language_for_identifier(locale_id);
    format_with_cldr(unit_key, fallback_symbol, &language, style, value, number_text)
}

/// Returns the standalone localized unit label (`style`: 1=short, 2=medium, 3=long).
pub(crate) fn standalone_unit_label(unit_key: &str, fallback_symbol: &str, locale_id: &str, style: isize) -> String {
    let language = language_for_identifier(locale_id);
    format_standalone_unit(unit_key, fallback_symbol, &language, style)
}

fn join_fallback(number_text: &str, symbol: &str, style: isize) -> String {
    if symbol.is_empty() {
        return number_text.to_string();
    }
    let tight = match style {
        STYLE_SHORT => true,
        STYLE_MEDIUM => matches!(symbol, "°" | "°C" | "°F" | "ʹ" | "ʺ"),
        _ => false,
    };
    if tight {
        format!("{number_text}{symbol}")
    } else {
        format!("{number_text} {symbol}")
    }
}

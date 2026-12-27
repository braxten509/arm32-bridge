//! Quantity formatters: `NSLengthFormatter`, `NSMassFormatter`, `NSEnergyFormatter`, and `NSMeasurementFormatter`.
//!
//! Used by `super::register` to format lengths, masses, energies, and `NSMeasurement` objects
//! using `NSFormattingUnitStyle` and locale-aware metric or imperial unit selection.
//!
//! Uses `super::{locale, units}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: unit and style constants, unit tables, `register`, shared formatting
//! helpers, length/mass/energy Objective-C methods, and `NSMeasurementFormatter` methods.

use super::locale::locale_identifier;
use super::units::send_for_double;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const INSTANCE_SIZE: usize = 8;

/// `NSFormattingUnitStyle` values.
const STYLE_SHORT: isize = 1;
const STYLE_MEDIUM: isize = 2;
const STYLE_LONG: isize = 3;

/// `NSLengthFormatterUnit` values.
const LENGTH_MILLIMETER: isize = 8;
const LENGTH_CENTIMETER: isize = 9;
const LENGTH_METER: isize = 11;
const LENGTH_KILOMETER: isize = 14;
const LENGTH_INCH: isize = 1281;
const LENGTH_FOOT: isize = 1282;
const LENGTH_YARD: isize = 1283;
const LENGTH_MILE: isize = 1284;

/// `NSMassFormatterUnit` values.
const MASS_GRAM: isize = 11;
const MASS_KILOGRAM: isize = 14;
const MASS_OUNCE: isize = 1537;
const MASS_POUND: isize = 1538;
const MASS_STONE: isize = 1539;

/// `NSEnergyFormatterUnit` values.
const ENERGY_JOULE: isize = 11;
const ENERGY_KILOJOULE: isize = 14;
const ENERGY_CALORIE: isize = 1793;
const ENERGY_KILOCALORIE: isize = 1794;

const METERS_PER_INCH: f64 = 0.0254;
const METERS_PER_FOOT: f64 = 0.3048;
const METERS_PER_YARD: f64 = 0.9144;
const YARDS_PER_METER: f64 = 1.0936;
const METERS_PER_MILE: f64 = 1609.344;
const KILOGRAMS_PER_OUNCE: f64 = 0.028_349_523_125;
const KILOGRAMS_PER_POUND: f64 = 0.453_592_37;
const KILOGRAMS_PER_STONE: f64 = 6.350_293_18;
const JOULES_PER_CALORIE: f64 = 4.184;
const JOULES_PER_KILOCALORIE: f64 = 4184.0;

const NUMBER_FORMATTER_KEY: &str = "quantityNumberFormatter";
const UNIT_STYLE_KEY: &str = "quantityUnitStyle";
const SPECIAL_USE_KEY: &str = "quantitySpecialUse";

struct UnitLabels {
    short: &'static str,
    medium: &'static str,
    singular: &'static str,
    plural: &'static str,
}

/// Registers `NSLengthFormatter`, `NSMassFormatter`, `NSEnergyFormatter`, and `NSMeasurementFormatter`.
pub(super) fn register() {
    register_length();
    register_mass();
    register_energy();
    super::measurement_formatter::register();
}

fn register_base_formatter(name: &str) -> crate::apple_objects::runtime::Class {
    let class = define_class(name, "NSFormatter", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", init_formatter as usize),
            ("numberFormatter", get_number_formatter as usize),
            ("setNumberFormatter:", set_number_formatter as usize),
            ("unitStyle", get_unit_style as usize),
            ("setUnitStyle:", set_unit_style as usize),
            ("getObjectValue:forString:errorDescription:", reject_parsing as usize),
        ],
    );
    class
}

fn register_length() {
    let class = register_base_formatter("NSLengthFormatter");
    methods(
        class,
        &[
            ("isForPersonHeightUse", get_special_use as usize),
            ("setForPersonHeightUse:", set_special_use as usize),
            ("stringFromValue:unit:", length_string_from_value as usize),
            ("stringFromMeters:", length_string_from_meters as usize),
            ("unitStringFromValue:unit:", length_unit_from_value as usize),
            ("unitStringFromMeters:usedUnit:", length_unit_from_meters as usize),
            ("stringForObjectValue:", length_for_object as usize),
        ],
    );
}

fn register_mass() {
    let class = register_base_formatter("NSMassFormatter");
    methods(
        class,
        &[
            ("isForPersonMassUse", get_special_use as usize),
            ("setForPersonMassUse:", set_special_use as usize),
            ("stringFromValue:unit:", mass_string_from_value as usize),
            ("stringFromKilograms:", mass_string_from_kilograms as usize),
            ("unitStringFromValue:unit:", mass_unit_from_value as usize),
            ("unitStringFromKilograms:usedUnit:", mass_unit_from_kilograms as usize),
            ("stringForObjectValue:", mass_for_object as usize),
        ],
    );
}

fn register_energy() {
    let class = register_base_formatter("NSEnergyFormatter");
    methods(
        class,
        &[
            ("isForFoodEnergyUse", get_special_use as usize),
            ("setForFoodEnergyUse:", set_special_use as usize),
            ("stringFromValue:unit:", energy_string_from_value as usize),
            ("stringFromJoules:", energy_string_from_joules as usize),
            ("unitStringFromValue:unit:", energy_unit_from_value as usize),
            ("unitStringFromJoules:usedUnit:", energy_unit_from_joules as usize),
            ("stringForObjectValue:", energy_for_object as usize),
        ],
    );
}

pub(super) extern "C" fn init_formatter(this: Id, _: Sel) -> Id {
    property_set(this, UNIT_STYLE_KEY, STYLE_MEDIUM as u64);
    this
}

pub(super) fn ensure_number_formatter(this: Id) -> Id {
    let stored = property_get(this, NUMBER_FORMATTER_KEY).unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let class = runtime::class_named("NSNumberFormatter");
    let formatter = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(formatter, "setNumberStyle:", &[1]);
    runtime::send(formatter, "setMaximumFractionDigits:", &[2]);
    property_set_object(this, NUMBER_FORMATTER_KEY, formatter);
    counted::release(formatter);
    property_get(this, NUMBER_FORMATTER_KEY).unwrap_or(0) as Id
}

pub(super) extern "C" fn get_number_formatter(this: Id, _: Sel) -> Id {
    ensure_number_formatter(this)
}

pub(super) extern "C" fn set_number_formatter(this: Id, _: Sel, formatter: Id) {
    if formatter == 0 {
        property_set_object(this, NUMBER_FORMATTER_KEY, 0);
        return;
    }
    let copied = runtime::send(formatter, "copy", &[]);
    property_set_object(this, NUMBER_FORMATTER_KEY, copied);
    counted::release(copied);
}

pub(super) extern "C" fn get_unit_style(this: Id, _: Sel) -> isize {
    property_get(this, UNIT_STYLE_KEY).map_or(STYLE_MEDIUM, |raw| raw as isize)
}

pub(super) extern "C" fn set_unit_style(this: Id, _: Sel, style: isize) {
    property_set(this, UNIT_STYLE_KEY, style as u64);
}

extern "C" fn get_special_use(this: Id, _: Sel) -> bool {
    property_get(this, SPECIAL_USE_KEY).unwrap_or(0) != 0
}

extern "C" fn set_special_use(this: Id, _: Sel, enabled: bool) {
    property_set(this, SPECIAL_USE_KEY, u64::from(enabled));
}

pub(super) extern "C" fn reject_parsing(
    _this: Id,
    _: Sel,
    _object_out: *mut Id,
    _text: Id,
    error_out: *mut Id,
) -> bool {
    if !error_out.is_null() {
        unsafe { *error_out = string::hand_out("Parsing is not supported by this formatter.") };
    }
    false
}

fn formatter_locale_id(this: Id) -> String {
    let custom = property_get(this, "measurementFormatterLocale").unwrap_or(0) as Id;
    let locale = if custom != 0 {
        custom
    } else {
        let number = ensure_number_formatter(this);
        let from_number = runtime::send(number, "locale", &[]);
        if from_number != 0 {
            from_number
        } else {
            runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
        }
    };
    locale_identifier(locale)
}

pub(super) fn uses_metric_system(this: Id) -> bool {
    let identifier = formatter_locale_id(this);
    let upper = identifier.to_ascii_uppercase();
    let region = upper
        .split(['_', '-'])
        .skip(1)
        .find(|part| part.len() == 2 && part.chars().all(|letter| letter.is_ascii_alphabetic()));
    !matches!(region, Some("US" | "LR" | "MM"))
}

fn is_british_locale(this: Id) -> bool {
    let upper = formatter_locale_id(this).to_ascii_uppercase();
    upper.split(['_', '-']).skip(1).any(|part| part == "GB")
}

pub(super) fn format_number(this: Id, amount: f64) -> String {
    let formatter = ensure_number_formatter(this);
    let number = crate::apple::core_data::collections::number_float(amount);
    let formatted = runtime::send(formatter, "stringFromNumber:", &[number]);
    string::get(formatted)
}

fn label_for_style(labels: &UnitLabels, amount: f64, style: isize) -> &'static str {
    match style {
        STYLE_SHORT => labels.short,
        STYLE_LONG => {
            if (amount.abs() - 1.0).abs() < 1e-9 {
                labels.singular
            } else {
                labels.plural
            }
        }
        _ => labels.medium,
    }
}

fn combine_amount_and_unit(this: Id, amount: f64, labels: &UnitLabels) -> Id {
    let style = get_unit_style(this, 0);
    let formatted_number = format_number(this, amount);
    let unit_text = label_for_style(labels, amount, style);
    let joined = if style == STYLE_SHORT && matches!(unit_text, "\"" | "'") {
        format!("{formatted_number}{unit_text}")
    } else {
        format!("{formatted_number} {unit_text}")
    };
    string::hand_out(&joined)
}

// ----- NSLengthFormatter -----

fn length_labels(unit: isize) -> UnitLabels {
    match unit {
        LENGTH_MILLIMETER => UnitLabels {
            short: "mm",
            medium: "mm",
            singular: "millimeter",
            plural: "millimeters",
        },
        LENGTH_CENTIMETER => UnitLabels {
            short: "cm",
            medium: "cm",
            singular: "centimeter",
            plural: "centimeters",
        },
        LENGTH_KILOMETER => UnitLabels {
            short: "km",
            medium: "km",
            singular: "kilometer",
            plural: "kilometers",
        },
        LENGTH_INCH => UnitLabels {
            short: "in",
            medium: "in",
            singular: "inch",
            plural: "inches",
        },
        LENGTH_FOOT => UnitLabels {
            short: "ft",
            medium: "ft",
            singular: "foot",
            plural: "feet",
        },
        LENGTH_YARD => UnitLabels {
            short: "yd",
            medium: "yd",
            singular: "yard",
            plural: "yards",
        },
        LENGTH_MILE => UnitLabels {
            short: "mi",
            medium: "mi",
            singular: "mile",
            plural: "miles",
        },
        _ => UnitLabels {
            short: "m",
            medium: "m",
            singular: "meter",
            plural: "meters",
        },
    }
}

fn choose_length_unit(this: Id, meters: f64) -> (f64, isize) {
    let absolute = meters.abs();
    if get_special_use(this, 0) {
        if uses_metric_system(this) {
            return (meters * 100.0, LENGTH_CENTIMETER);
        }
        return (meters / METERS_PER_FOOT, LENGTH_FOOT);
    }
    if uses_metric_system(this) {
        if absolute >= 1000.0 {
            (meters / 1000.0, LENGTH_KILOMETER)
        } else if absolute >= 1.0 || absolute == 0.0 {
            (meters, LENGTH_METER)
        } else if absolute >= 0.01 {
            (meters * 100.0, LENGTH_CENTIMETER)
        } else {
            (meters * 1000.0, LENGTH_MILLIMETER)
        }
    } else if absolute >= METERS_PER_MILE {
        (meters / METERS_PER_MILE, LENGTH_MILE)
    } else if absolute >= METERS_PER_YARD * 10.0 {
        (meters * YARDS_PER_METER, LENGTH_YARD)
    } else if absolute >= METERS_PER_FOOT {
        (meters / METERS_PER_FOOT, LENGTH_FOOT)
    } else {
        (meters / METERS_PER_INCH, LENGTH_INCH)
    }
}

extern "C" fn length_string_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = length_labels(unit);
    combine_amount_and_unit(this, amount, &labels)
}

extern "C" fn length_string_from_meters(this: Id, _: Sel, meters: f64) -> Id {
    if get_special_use(this, 0) && !uses_metric_system(this) {
        let total_inches = meters / METERS_PER_INCH;
        let feet = (total_inches / 12.0).trunc();
        let inches = (total_inches - feet * 12.0).abs();
        let style = get_unit_style(this, 0);
        let text = match style {
            STYLE_LONG => format!(
                "{} {}, {} {}",
                format_number(this, feet),
                label_for_style(&length_labels(LENGTH_FOOT), feet, STYLE_LONG),
                format_number(this, inches),
                label_for_style(&length_labels(LENGTH_INCH), inches, STYLE_LONG),
            ),
            STYLE_SHORT => format!("{}' {}\"", format_number(this, feet), format_number(this, inches)),
            _ => format!("{} ft, {} in", format_number(this, feet), format_number(this, inches)),
        };
        return string::hand_out(&text);
    }
    let (converted, unit) = choose_length_unit(this, meters);
    length_string_from_value(this, 0, converted, unit)
}

extern "C" fn length_unit_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = length_labels(unit);
    string::hand_out(label_for_style(&labels, amount, get_unit_style(this, 0)))
}

extern "C" fn length_unit_from_meters(this: Id, _: Sel, meters: f64, used_unit: *mut isize) -> Id {
    let (converted, unit) = choose_length_unit(this, meters);
    if !used_unit.is_null() {
        unsafe { *used_unit = unit };
    }
    length_unit_from_value(this, 0, converted, unit)
}

extern "C" fn length_for_object(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 || !runtime::responds(object, "doubleValue") {
        return 0;
    }
    length_string_from_meters(this, 0, send_for_double(object, "doubleValue"))
}

// ----- NSMassFormatter -----

fn mass_labels(unit: isize) -> UnitLabels {
    match unit {
        MASS_GRAM => UnitLabels {
            short: "g",
            medium: "g",
            singular: "gram",
            plural: "grams",
        },
        MASS_OUNCE => UnitLabels {
            short: "oz",
            medium: "oz",
            singular: "ounce",
            plural: "ounces",
        },
        MASS_POUND => UnitLabels {
            short: "lb",
            medium: "lb",
            singular: "pound",
            plural: "pounds",
        },
        MASS_STONE => UnitLabels {
            short: "st",
            medium: "st",
            singular: "stone",
            plural: "stone",
        },
        _ => UnitLabels {
            short: "kg",
            medium: "kg",
            singular: "kilogram",
            plural: "kilograms",
        },
    }
}

fn choose_mass_unit(this: Id, kilograms: f64) -> (f64, isize) {
    let absolute = kilograms.abs();
    if get_special_use(this, 0) {
        if is_british_locale(this) {
            return (kilograms / KILOGRAMS_PER_STONE, MASS_STONE);
        }
        if uses_metric_system(this) {
            return (kilograms, MASS_KILOGRAM);
        }
        return (kilograms / KILOGRAMS_PER_POUND, MASS_POUND);
    }
    if uses_metric_system(this) {
        if absolute >= 1.0 || absolute == 0.0 {
            (kilograms, MASS_KILOGRAM)
        } else {
            (kilograms * 1000.0, MASS_GRAM)
        }
    } else if absolute >= KILOGRAMS_PER_POUND {
        (kilograms / KILOGRAMS_PER_POUND, MASS_POUND)
    } else {
        (kilograms / KILOGRAMS_PER_OUNCE, MASS_OUNCE)
    }
}

extern "C" fn mass_string_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = mass_labels(unit);
    combine_amount_and_unit(this, amount, &labels)
}

extern "C" fn mass_string_from_kilograms(this: Id, _: Sel, kilograms: f64) -> Id {
    let (converted, unit) = choose_mass_unit(this, kilograms);
    mass_string_from_value(this, 0, converted, unit)
}

extern "C" fn mass_unit_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = mass_labels(unit);
    string::hand_out(label_for_style(&labels, amount, get_unit_style(this, 0)))
}

extern "C" fn mass_unit_from_kilograms(this: Id, _: Sel, kilograms: f64, used_unit: *mut isize) -> Id {
    let (converted, unit) = choose_mass_unit(this, kilograms);
    if !used_unit.is_null() {
        unsafe { *used_unit = unit };
    }
    mass_unit_from_value(this, 0, converted, unit)
}

extern "C" fn mass_for_object(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 || !runtime::responds(object, "doubleValue") {
        return 0;
    }
    mass_string_from_kilograms(this, 0, send_for_double(object, "doubleValue"))
}

// ----- NSEnergyFormatter -----

fn energy_labels(unit: isize, for_food: bool) -> UnitLabels {
    match unit {
        ENERGY_KILOJOULE => UnitLabels {
            short: "kJ",
            medium: "kJ",
            singular: "kilojoule",
            plural: "kilojoules",
        },
        ENERGY_CALORIE => UnitLabels {
            short: "cal",
            medium: "cal",
            singular: "calorie",
            plural: "calories",
        },
        ENERGY_KILOCALORIE => {
            if for_food {
                UnitLabels {
                    short: "Cal",
                    medium: "Cal",
                    singular: "Calorie",
                    plural: "Calories",
                }
            } else {
                UnitLabels {
                    short: "kcal",
                    medium: "kcal",
                    singular: "kilocalorie",
                    plural: "kilocalories",
                }
            }
        }
        _ => UnitLabels {
            short: "J",
            medium: "J",
            singular: "joule",
            plural: "joules",
        },
    }
}

fn choose_energy_unit(this: Id, joules: f64) -> (f64, isize) {
    let absolute = joules.abs();
    if get_special_use(this, 0) {
        if uses_metric_system(this) && !is_british_locale(this) {
            return (joules / 1000.0, ENERGY_KILOJOULE);
        }
        if absolute <= JOULES_PER_KILOCALORIE {
            return (joules / JOULES_PER_CALORIE, ENERGY_CALORIE);
        }
        return (joules / JOULES_PER_KILOCALORIE, ENERGY_KILOCALORIE);
    }
    if uses_metric_system(this) {
        if absolute >= 1000.0 {
            (joules / 1000.0, ENERGY_KILOJOULE)
        } else {
            (joules, ENERGY_JOULE)
        }
    } else if absolute > JOULES_PER_KILOCALORIE {
        (joules / JOULES_PER_KILOCALORIE, ENERGY_KILOCALORIE)
    } else {
        (joules / JOULES_PER_CALORIE, ENERGY_CALORIE)
    }
}

extern "C" fn energy_string_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = energy_labels(unit, get_special_use(this, 0));
    combine_amount_and_unit(this, amount, &labels)
}

extern "C" fn energy_string_from_joules(this: Id, _: Sel, joules: f64) -> Id {
    let (converted, unit) = choose_energy_unit(this, joules);
    energy_string_from_value(this, 0, converted, unit)
}

extern "C" fn energy_unit_from_value(this: Id, _: Sel, amount: f64, unit: isize) -> Id {
    let labels = energy_labels(unit, get_special_use(this, 0));
    string::hand_out(label_for_style(&labels, amount, get_unit_style(this, 0)))
}

extern "C" fn energy_unit_from_joules(this: Id, _: Sel, joules: f64, used_unit: *mut isize) -> Id {
    let (converted, unit) = choose_energy_unit(this, joules);
    if !used_unit.is_null() {
        unsafe { *used_unit = unit };
    }
    energy_unit_from_value(this, 0, converted, unit)
}

extern "C" fn energy_for_object(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 || !runtime::responds(object, "doubleValue") {
        return 0;
    }
    energy_string_from_joules(this, 0, send_for_double(object, "doubleValue"))
}

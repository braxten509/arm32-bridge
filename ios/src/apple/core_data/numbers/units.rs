//! Foundation's units of measure and their converters.
//!
//! `NSUnit`, `NSDimension`, `NSUnitConverter`, `NSUnitConverterLinear`, and `NSUnitDuration`.
//!
//! Used by `super::register` and `super::measurement`. Uses `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the duration table, `register`, calls that pass doubles (shared with
//! `super::measurement`), `NSUnit` and `NSDimension`, the converters, and `NSUnitDuration`.

use std::sync::OnceLock;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
pub(super) const BOOL_MASK: usize = 0xFF;
const SYMBOL: &str = "unitSymbol";
const CONVERTER: &str = "unitConverter";
const COEFFICIENT: &str = "unitCoefficient";
const CONSTANT: &str = "unitConstant";

/// Every `NSUnitDuration`: its symbol and how many seconds one is.
const DURATIONS: [(&str, f64); 7] = [
    ("hr", 3600.0),
    ("min", 60.0),
    ("sec", 1.0),
    ("ms", 1e-3),
    ("µs", 1e-6),
    ("ns", 1e-9),
    ("ps", 1e-12),
];
const HOURS: usize = 0;
const MINUTES: usize = 1;
const SECONDS: usize = 2;
const MILLISECONDS: usize = 3;
const MICROSECONDS: usize = 4;
const NANOSECONDS: usize = 5;
const PICOSECONDS: usize = 6;

/// Registers the unit and converter classes.
pub(super) fn register() {
    register_units();
    register_converters();
    register_durations();
}

/// Sends a message answering a `double`, with no other argument.
pub(super) fn send_for_double(object: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(object, selector)
        }
        None => 0.0,
    }
}

/// Sends a message taking one `double` and answering one (the converter methods).
pub(super) fn convert(converter: Id, name: &str, value: f64) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(converter, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, f64) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(converter, selector, value)
        }
        None => value,
    }
}

/// `-encodeDouble:forKey:` on a coder.
pub(super) fn encode_double(coder: Id, value: f64, key: &str) {
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let method: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        method(coder, selector, value, string::make(key));
    }
}

/// `-decodeDoubleForKey:` on a coder.
pub(super) fn decode_double(coder: Id, key: &str) -> f64 {
    let selector = runtime::sel("decodeDoubleForKey:");
    match runtime::imp_for(coder, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(coder, selector, string::make(key))
        }
        None => 0.0,
    }
}

pub(super) fn is_kind(object: Id, class_name: &str) -> bool {
    let class = runtime::class_named(class_name);
    object != 0 && runtime::send(object, "isKindOfClass:", &[class]) & BOOL_MASK != 0
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn decode_object(coder: Id, key: &str) -> Id {
    runtime::send(coder, "decodeObjectForKey:", &[string::make(key)])
}

fn encode_object(coder: Id, object: Id, key: &str) {
    runtime::send(coder, "encodeObject:forKey:", &[object, string::make(key)]);
}

// ----- NSUnit and NSDimension -----

fn register_units() {
    let unit = define_class("NSUnit", "NSObject", INSTANCE_SIZE);
    class_methods(unit, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        unit,
        &[
            ("initWithSymbol:", init_with_symbol as usize),
            ("symbol", symbol as usize),
            ("isEqual:", unit_is_equal as usize),
            ("hash", unit_hash as usize),
            ("description", unit_description as usize),
            ("copyWithZone:", same_object as usize),
            ("encodeWithCoder:", unit_encode as usize),
            ("initWithCoder:", unit_decode as usize),
        ],
    );

    let dimension = define_class("NSDimension", "NSUnit", INSTANCE_SIZE);
    class_methods(dimension, &[("baseUnit", no_base_unit as usize)]);
    methods(
        dimension,
        &[
            ("initWithSymbol:converter:", init_with_converter as usize),
            ("converter", converter as usize),
            ("isEqual:", dimension_is_equal as usize),
            ("encodeWithCoder:", dimension_encode as usize),
            ("initWithCoder:", dimension_decode as usize),
        ],
    );
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

/// Units and converters never change, so a copy is the same object.
extern "C" fn same_object(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn init_with_symbol(this: Id, _: Sel, text: Id) -> Id {
    let copied = match text {
        0 => string::make(""),
        text => runtime::send(text, "copy", &[]),
    };
    property_set_object(this, SYMBOL, copied);
    this
}

extern "C" fn symbol(this: Id, _: Sel) -> Id {
    stored(this, SYMBOL)
}

fn symbol_text(unit: Id) -> String {
    string::get(runtime::send(unit, "symbol", &[]))
}

extern "C" fn unit_is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || is_kind(other, "NSUnit")
            && runtime::send(this, "class", &[]) == runtime::send(other, "class", &[])
            && symbol_text(this) == symbol_text(other)
}

extern "C" fn unit_hash(this: Id, _: Sel) -> usize {
    string::cf_hash(stored(this, SYMBOL)) as usize
}

extern "C" fn unit_description(this: Id, _: Sel) -> Id {
    string::make(&symbol_text(this))
}

extern "C" fn unit_encode(this: Id, _: Sel, coder: Id) {
    encode_object(coder, stored(this, SYMBOL), "NS.symbol");
}

extern "C" fn unit_decode(this: Id, selector: Sel, coder: Id) -> Id {
    init_with_symbol(this, selector, decode_object(coder, "NS.symbol"))
}

/// `NSDimension` itself has no base unit; each subclass names its own.
extern "C" fn no_base_unit(_: Class, _: Sel) -> Id {
    0
}

extern "C" fn init_with_converter(this: Id, selector: Sel, text: Id, converter: Id) -> Id {
    init_with_symbol(this, selector, text);
    property_set_object(this, CONVERTER, converter);
    this
}

extern "C" fn converter(this: Id, _: Sel) -> Id {
    stored(this, CONVERTER)
}

extern "C" fn dimension_is_equal(this: Id, selector: Sel, other: Id) -> bool {
    if !unit_is_equal(this, selector, other) {
        return false;
    }
    let mine = runtime::send(this, "converter", &[]);
    let theirs = runtime::send(other, "converter", &[]);
    mine == theirs || mine != 0 && runtime::send(mine, "isEqual:", &[theirs]) & BOOL_MASK != 0
}

extern "C" fn dimension_encode(this: Id, selector: Sel, coder: Id) {
    unit_encode(this, selector, coder);
    encode_object(coder, stored(this, CONVERTER), "NS.converter");
}

extern "C" fn dimension_decode(this: Id, selector: Sel, coder: Id) -> Id {
    unit_decode(this, selector, coder);
    property_set_object(this, CONVERTER, decode_object(coder, "NS.converter"));
    this
}

// ----- Converters -----

fn register_converters() {
    let converter = define_class("NSUnitConverter", "NSObject", INSTANCE_SIZE);
    methods(
        converter,
        &[
            ("baseUnitValueFromValue:", unchanged as usize),
            ("valueFromBaseUnitValue:", unchanged as usize),
        ],
    );

    let linear = define_class("NSUnitConverterLinear", "NSUnitConverter", INSTANCE_SIZE);
    class_methods(linear, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        linear,
        &[
            ("initWithCoefficient:", init_with_coefficient as usize),
            ("initWithCoefficient:constant:", init_linear as usize),
            ("coefficient", coefficient as usize),
            ("constant", constant as usize),
            ("baseUnitValueFromValue:", to_base as usize),
            ("valueFromBaseUnitValue:", from_base as usize),
            ("isEqual:", linear_is_equal as usize),
            ("hash", linear_hash as usize),
            ("copyWithZone:", same_object as usize),
            ("encodeWithCoder:", linear_encode as usize),
            ("initWithCoder:", linear_decode as usize),
        ],
    );
}

extern "C" fn unchanged(_: Id, _: Sel, value: f64) -> f64 {
    value
}

extern "C" fn init_linear(this: Id, _: Sel, coefficient: f64, constant: f64) -> Id {
    property_set(this, COEFFICIENT, coefficient.to_bits());
    property_set(this, CONSTANT, constant.to_bits());
    this
}

extern "C" fn init_with_coefficient(this: Id, selector: Sel, coefficient: f64) -> Id {
    init_linear(this, selector, coefficient, 0.0)
}

extern "C" fn coefficient(this: Id, _: Sel) -> f64 {
    property_get(this, COEFFICIENT).map_or(1.0, f64::from_bits)
}

extern "C" fn constant(this: Id, _: Sel) -> f64 {
    property_get(this, CONSTANT).map_or(0.0, f64::from_bits)
}

extern "C" fn to_base(this: Id, selector: Sel, value: f64) -> f64 {
    value * coefficient(this, selector) + constant(this, selector)
}

extern "C" fn from_base(this: Id, selector: Sel, value: f64) -> f64 {
    (value - constant(this, selector)) / coefficient(this, selector)
}

extern "C" fn linear_is_equal(this: Id, selector: Sel, other: Id) -> bool {
    is_kind(other, "NSUnitConverterLinear")
        && coefficient(this, selector) == coefficient(other, selector)
        && constant(this, selector) == constant(other, selector)
}

extern "C" fn linear_hash(this: Id, selector: Sel) -> usize {
    (coefficient(this, selector).to_bits() ^ constant(this, selector).to_bits().rotate_left(32)) as usize
}

extern "C" fn linear_encode(this: Id, selector: Sel, coder: Id) {
    encode_double(coder, coefficient(this, selector), "NS.coefficient");
    encode_double(coder, constant(this, selector), "NS.constant");
}

extern "C" fn linear_decode(this: Id, selector: Sel, coder: Id) -> Id {
    let coefficient = decode_double(coder, "NS.coefficient");
    init_linear(this, selector, coefficient, decode_double(coder, "NS.constant"))
}

// ----- NSUnitDuration -----

fn register_durations() {
    let duration = define_class("NSUnitDuration", "NSDimension", INSTANCE_SIZE);
    class_methods(
        duration,
        &[
            ("baseUnit", seconds as usize),
            ("hours", hours as usize),
            ("minutes", minutes as usize),
            ("seconds", seconds as usize),
            ("milliseconds", milliseconds as usize),
            ("microseconds", microseconds as usize),
            ("nanoseconds", nanoseconds as usize),
            ("picoseconds", picoseconds as usize),
        ],
    );
}

/// The shared unit of `DURATIONS[index]`, made on first use.
fn duration_unit(index: usize) -> Id {
    static UNITS: [OnceLock<Id>; DURATIONS.len()] = [const { OnceLock::new() }; DURATIONS.len()];
    *UNITS[index].get_or_init(|| {
        let (symbol, seconds) = DURATIONS[index];
        let converter = runtime::alloc_instance(runtime::class_named("NSUnitConverterLinear"));
        init_linear(converter, 0, seconds, 0.0);
        let unit = runtime::alloc_instance(runtime::class_named("NSUnitDuration"));
        init_with_converter(unit, 0, string::make(symbol), converter)
    })
}

macro_rules! duration {
    ($name:ident, $index:expr) => {
        extern "C" fn $name(_: Class, _: Sel) -> Id {
            duration_unit($index)
        }
    };
}

duration!(hours, HOURS);
duration!(minutes, MINUTES);
duration!(seconds, SECONDS);
duration!(milliseconds, MILLISECONDS);
duration!(microseconds, MICROSECONDS);
duration!(nanoseconds, NANOSECONDS);
duration!(picoseconds, PICOSECONDS);

//! Foundation `NSMeasurement`: an amount with its unit, converted and added through base units.
//!
//! Used by `super::register`. Uses `super::units` (converters and double-passing calls),
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: property keys, `register`, conversion, arithmetic, and comparing,
//! copying, and coding.

use super::units::{convert, decode_double, encode_double, is_kind, send_for_double, BOOL_MASK};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const VALUE: &str = "measurementValue";
const UNIT: &str = "measurementUnit";

/// Registers `NSMeasurement`.
pub(super) fn register() {
    let class = define_class("NSMeasurement", "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        class,
        &[
            ("initWithDoubleValue:unit:", init as usize),
            ("doubleValue", double_value as usize),
            ("unit", unit as usize),
            ("canBeConvertedToUnit:", can_convert as usize),
            ("measurementByConvertingToUnit:", converting as usize),
            ("measurementByAddingMeasurement:", adding as usize),
            ("measurementBySubtractingMeasurement:", subtracting as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", describe as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init(this: Id, _: Sel, value: f64, unit: Id) -> Id {
    property_set(this, VALUE, value.to_bits());
    property_set_object(this, UNIT, unit);
    this
}

extern "C" fn double_value(this: Id, _: Sel) -> f64 {
    property_get(this, VALUE).map_or(0.0, f64::from_bits)
}

extern "C" fn unit(this: Id, _: Sel) -> Id {
    property_get(this, UNIT).unwrap_or(0) as Id
}

fn measurement(value: f64, unit: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("NSMeasurement"));
    runtime::send(init(made, 0, value, unit), "autorelease", &[])
}

/// Two units share a dimension when both are `NSDimension`s of the same class.
fn same_dimension(first: Id, second: Id) -> bool {
    is_kind(first, "NSDimension")
        && is_kind(second, "NSDimension")
        && runtime::send(first, "class", &[]) == runtime::send(second, "class", &[])
}

fn units_equal(first: Id, second: Id) -> bool {
    first == second || first != 0 && runtime::send(first, "isEqual:", &[second]) & BOOL_MASK != 0
}

/// The amount in the dimension's base unit.
fn base_value(value: f64, unit: Id) -> f64 {
    convert(runtime::send(unit, "converter", &[]), "baseUnitValueFromValue:", value)
}

fn base_unit_of(unit: Id) -> Id {
    runtime::send(runtime::send(unit, "class", &[]), "baseUnit", &[])
}

extern "C" fn can_convert(this: Id, selector: Sel, target: Id) -> bool {
    let own = unit(this, selector);
    same_dimension(own, target) || units_equal(own, target)
}

extern "C" fn converting(this: Id, selector: Sel, target: Id) -> Id {
    let own = unit(this, selector);
    let value = double_value(this, selector);
    if units_equal(own, target) {
        return measurement(value, target);
    }
    if !same_dimension(own, target) {
        collections::raise_named(
            "NSInvalidArgumentException",
            "cannot convert between units of different dimensions".into(),
        );
        return 0;
    }
    let converter = runtime::send(target, "converter", &[]);
    measurement(
        convert(converter, "valueFromBaseUnitValue:", base_value(value, own)),
        target,
    )
}

/// Same units combine directly; units of one dimension combine in its base unit.
fn combined(this: Id, other: Id, sign: f64) -> Id {
    let (own, theirs) = (unit(this, 0), runtime::send(other, "unit", &[]));
    let (value, added) = (double_value(this, 0), send_for_double(other, "doubleValue"));
    if units_equal(own, theirs) {
        return measurement(value + sign * added, own);
    }
    if !same_dimension(own, theirs) {
        collections::raise_named(
            "NSInvalidArgumentException",
            "cannot add measurements of different dimensions".into(),
        );
        return 0;
    }
    let total = base_value(value, own) + sign * base_value(added, theirs);
    measurement(total, base_unit_of(own))
}

extern "C" fn adding(this: Id, _: Sel, other: Id) -> Id {
    combined(this, other, 1.0)
}

extern "C" fn subtracting(this: Id, _: Sel, other: Id) -> Id {
    combined(this, other, -1.0)
}

extern "C" fn is_equal(this: Id, selector: Sel, other: Id) -> bool {
    if !is_kind(other, "NSMeasurement") {
        return false;
    }
    let (own, theirs) = (unit(this, selector), runtime::send(other, "unit", &[]));
    let (value, their_value) = (double_value(this, selector), send_for_double(other, "doubleValue"));
    if units_equal(own, theirs) {
        return value == their_value;
    }
    same_dimension(own, theirs) && base_value(value, own) == base_value(their_value, theirs)
}

/// Equal amounts in different units must hash alike, so a dimension hashes its base value.
extern "C" fn hash(this: Id, selector: Sel) -> usize {
    let own = unit(this, selector);
    let value = double_value(this, selector);
    let amount = if is_kind(own, "NSDimension") {
        base_value(value, own)
    } else {
        value
    };
    amount.to_bits() as usize
}

extern "C" fn describe(this: Id, selector: Sel) -> Id {
    let symbol = runtime::send(unit(this, selector), "symbol", &[]);
    string::make(&format!(
        "<NSMeasurement: {this:#x}> value: {:.6} unit: {}",
        double_value(this, selector),
        string::get(symbol)
    ))
}

/// Measurements are immutable, so a copy is the same object.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn encode(this: Id, selector: Sel, coder: Id) {
    encode_double(coder, double_value(this, selector), "NS.dblval");
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[unit(this, selector), string::make("NS.unit")],
    );
}

extern "C" fn decode(this: Id, selector: Sel, coder: Id) -> Id {
    let value = decode_double(coder, "NS.dblval");
    let unit = runtime::send(coder, "decodeObjectForKey:", &[string::make("NS.unit")]);
    init(this, selector, value, unit)
}

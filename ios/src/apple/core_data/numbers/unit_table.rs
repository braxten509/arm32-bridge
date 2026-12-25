//! Apple's ready-made units: metres, hours, degrees, bytes and the rest.
//!
//! Used by `super::units`. Uses the table `units.tsv` (class, class property, symbol, factor),
//! which holds what an iPhone answers for each unit, and the converters of `super::units`.
//!
//! Main parts, in order: the table's rows, `register`, handing out units, and the converter for
//! amounts that go the other way round (miles per gallon).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::units::{init_linear, init_with_converter, INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TABLE: &str = include_str!("units.tsv");
const DIVIDED: &str = "divided";
const RECIPROCAL_CLASS: &str = "NSUnitConverterReciprocal";
const RECIPROCAL: &str = "unitReciprocal";

struct Row {
    class_name: &'static str,
    property: &'static str,
    symbol: &'static str,
    factor: f64,
    /// Nothing for an amount that divides the factor.
    added: Option<f64>,
    is_base: bool,
}

fn rows() -> &'static [Row] {
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| {
        TABLE
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let mut columns = line.split('\t');
                let mut next = || columns.next().expect("a full row of units.tsv");
                let (class_name, property, symbol) = (next(), next(), next());
                let factor = next().parse().expect("a factor");
                let added = Some(next())
                    .filter(|&text| text != DIVIDED)
                    .map(|text| text.parse().expect("a number"));
                Row {
                    class_name,
                    property,
                    symbol,
                    factor,
                    added,
                    is_base: columns.next().is_some(),
                }
            })
            .collect()
    })
}

/// Registers every kind of unit, with a class method for each unit.
pub(super) fn register() {
    let reciprocal = define_class(RECIPROCAL_CLASS, "NSUnitConverter", INSTANCE_SIZE);
    methods(
        reciprocal,
        &[
            ("baseUnitValueFromValue:", divide as usize),
            ("valueFromBaseUnitValue:", divide as usize),
        ],
    );
    let mut class = 0;
    let mut class_name = "";
    for row in rows() {
        // The rows of a class stand together.
        if row.class_name != class_name {
            class_name = row.class_name;
            class = define_class(class_name, "NSDimension", INSTANCE_SIZE);
        }
        class_methods(class, &[(row.property, named_unit as usize)]);
        if row.is_base {
            class_methods(class, &[("baseUnit", base_unit as usize)]);
        }
    }
}

/// The unit of the class method that was called, on its own class or one made from it.
extern "C" fn named_unit(class: Class, selector: Sel) -> Id {
    let property = runtime::lock().sel_name(selector);
    find(class, |row| row.property == property)
}

extern "C" fn base_unit(class: Class, _: Sel) -> Id {
    find(class, |row| row.is_base)
}

fn find(class: Class, wanted: impl Fn(&Row) -> bool) -> Id {
    let belongs = |row: &Row| {
        let known = runtime::class_named(row.class_name);
        runtime::lock().is_subclass(class, known)
    };
    rows()
        .iter()
        .position(|row| wanted(row) && belongs(row))
        .map_or(0, shared_unit)
}

/// The one unit of a row, made on first use.
fn shared_unit(index: usize) -> Id {
    static UNITS: Mutex<Option<HashMap<usize, Id>>> = Mutex::new(None);
    let mut units = UNITS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *units.get_or_insert_default().entry(index).or_insert_with(|| {
        let row = &rows()[index];
        let new = |name: &str| runtime::alloc_instance(runtime::class_named(name));
        let converter = match row.added {
            Some(added) => init_linear(new("NSUnitConverterLinear"), 0, row.factor, added),
            None => {
                let converter = new(RECIPROCAL_CLASS);
                property_set(converter, RECIPROCAL, row.factor.to_bits());
                converter
            }
        };
        init_with_converter(new(row.class_name), 0, string::make(row.symbol), converter)
    })
}

/// Both ways round it is the same sum.
extern "C" fn divide(this: Id, _: Sel, value: f64) -> f64 {
    property_get(this, RECIPROCAL).map_or(value, f64::from_bits) / value
}

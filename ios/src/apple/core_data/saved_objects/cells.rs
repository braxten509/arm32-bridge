//! Turning a saved value into the object a game gets, and back.
//!
//! Used by `super::{objects, saving, fetching, whole_file}`. Uses `super::{shapes, state}`, `core_data::{collections,
//! data, string}`, `services::extras` for dates and `apple_objects::runtime`.
//!
//! Main parts, in order: `to_object`, `to_plain`, the value transformers, and `fits` (whether a value is of the
//! right class).

use super::shapes::Kind;
use super::state::{Cell, Kept};
use crate::apple::core_data::newer::transformers::unpacks;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// Names of the transformer Apple uses when a model names none: it archives.
const ARCHIVING: [&str; 3] = ["", "NSKeyedUnarchiveFromData", "NSSecureUnarchiveFromData"];
const UUID_BYTES: usize = 16;

/// The object a game gets for a value; 0 for nothing.
pub(super) fn to_object(cell: &Cell, kind: Kind, transformer: &str) -> Id {
    match (cell, kind) {
        (Cell::Object(kept), _) => kept.0,
        (Cell::Whole(value), Kind::Flag) => collections::number_bool(*value != 0),
        (Cell::Whole(value), Kind::Real) => collections::number_float(*value as f64),
        (Cell::Whole(value), Kind::Date) => extras::date(*value as f64),
        (Cell::Whole(value), Kind::Decimal) => decimal(&value.to_string()),
        (Cell::Whole(value), _) => collections::number_int(*value),
        (Cell::Real(value), Kind::Date) => extras::date(*value),
        (Cell::Real(value), Kind::Decimal) => decimal(&value.to_string()),
        (Cell::Real(value), Kind::Whole) => collections::number_int(*value as i64),
        (Cell::Real(value), _) => collections::number_float(*value),
        (Cell::Text(text), Kind::Decimal) => decimal(text),
        (Cell::Text(text), Kind::Address) => runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:",
            &[counted::autorelease(string::make(text))],
        ),
        (Cell::Text(text), _) => counted::autorelease(string::make(text)),
        (Cell::Bytes(bytes), Kind::Uuid) if bytes.len() == UUID_BYTES => {
            let object = runtime::send(runtime::class_named("NSUUID"), "alloc", &[]);
            counted::autorelease(runtime::send(object, "initWithUUIDBytes:", &[bytes.as_ptr() as usize]))
        }
        (Cell::Bytes(bytes), Kind::Transformed) => from_bytes(counted::autorelease(data::make(bytes)), transformer),
        (Cell::Bytes(bytes), _) => counted::autorelease(data::make(bytes)),
        (Cell::Nothing | Cell::One(_) | Cell::Many(_), _) => 0,
    }
}

fn decimal(text: &str) -> Id {
    let text = counted::autorelease(string::make(text));
    runtime::send(
        runtime::class_named("NSDecimalNumber"),
        "decimalNumberWithString:",
        &[text],
    )
}

/// A value as it is saved.
pub(super) fn to_plain(cell: &Cell, kind: Kind, transformer: &str) -> Cell {
    let Cell::Object(kept) = cell else {
        return cell.clone();
    };
    let object = suited(kept.0, kind);
    if object == 0 {
        return Cell::Nothing;
    }
    match kind {
        Kind::Whole | Kind::Flag => Cell::Whole(collections::number_as_i64(object)),
        Kind::Real => Cell::Real(collections::number_as_f64(object)),
        Kind::Date => Cell::Real(extras::date_value(object)),
        Kind::Decimal => Cell::Text(string::get(runtime::send(object, "description", &[])).into()),
        Kind::Text => Cell::Text(string::get(object).into()),
        Kind::Bytes => Cell::Bytes(data::bytes(object).into()),
        Kind::Uuid => {
            let mut bytes = [0u8; UUID_BYTES];
            runtime::send(object, "getUUIDBytes:", &[bytes.as_mut_ptr() as usize]);
            Cell::Bytes(bytes.as_slice().into())
        }
        Kind::Address => Cell::Text(string::get(runtime::send(object, "absoluteString", &[])).into()),
        Kind::Transformed => match into_bytes(object, transformer) {
            0 => Cell::Nothing,
            bytes => Cell::Bytes(data::bytes(bytes).into()),
        },
        Kind::Unknown => Cell::Nothing,
    }
}

/// The value, or what a text or number stands for where another class is needed; 0 if it can't be that. Only requests
/// that change many objects at once give such values.
fn suited(object: Id, kind: Kind) -> Id {
    let is_text = string::is_string(object);
    match kind {
        Kind::Whole | Kind::Flag if is_text => {
            collections::number_int(runtime::send(object, "longLongValue", &[]) as i64)
        }
        Kind::Real if is_text => {
            let value = string::get(object).trim().parse::<f64>();
            collections::number_float(value.unwrap_or(0.0))
        }
        Kind::Decimal if is_text || collections::is_number(object) => object,
        Kind::Text if collections::is_number(object) => runtime::send(object, "stringValue", &[]),
        _ => {
            let fits = |class: &str| runtime::is_kind_of(object, runtime::class_named(class));
            if wanted_class(kind).is_none_or(fits) {
                object
            } else {
                0
            }
        }
    }
}

fn transformer_named(name: &str) -> Id {
    if ARCHIVING.contains(&name.trim_end_matches("TransformerName")) {
        return 0;
    }
    let name = counted::autorelease(string::make(name));
    runtime::send(
        runtime::class_named("NSValueTransformer"),
        "valueTransformerForName:",
        &[name],
    )
}

fn into_bytes(object: Id, transformer: &str) -> Id {
    match transformer_named(transformer) {
        0 => runtime::send(
            runtime::class_named("NSKeyedArchiver"),
            "archivedDataWithRootObject:",
            &[object],
        ),
        // One that makes objects of data is asked for the way back.
        transformer if unpacks(transformer) => runtime::send(transformer, "reverseTransformedValue:", &[object]),
        transformer => runtime::send(transformer, "transformedValue:", &[object]),
    }
}

fn from_bytes(bytes: Id, transformer: &str) -> Id {
    match transformer_named(transformer) {
        0 => runtime::send(
            runtime::class_named("NSKeyedUnarchiver"),
            "unarchiveObjectWithData:",
            &[bytes],
        ),
        transformer if unpacks(transformer) => runtime::send(transformer, "transformedValue:", &[bytes]),
        transformer => runtime::send(transformer, "reverseTransformedValue:", &[bytes]),
    }
}

/// Keeps what a game sets: text and data that may change later are copied, as Apple copies them.
pub(super) fn taken(object: Id, kind: Kind) -> Cell {
    if object == 0 || object == runtime::send(runtime::class_named("NSNull"), "null", &[]) {
        return Cell::Nothing;
    }
    if !matches!(kind, Kind::Text | Kind::Bytes) {
        return Kept::cell(object);
    }
    let copy = runtime::send(object, "copy", &[]);
    let cell = Kept::cell(copy);
    counted::release(copy);
    cell
}

/// The class a value has to have, for the attributes that insist on one.
pub(super) fn wanted_class(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Whole | Kind::Flag | Kind::Real => Some("NSNumber"),
        Kind::Decimal => Some("NSDecimalNumber"),
        Kind::Text => Some("NSString"),
        Kind::Date => Some("NSDate"),
        Kind::Bytes => Some("NSData"),
        Kind::Uuid => Some("NSUUID"),
        Kind::Address => Some("NSURL"),
        Kind::Transformed | Kind::Unknown => None,
    }
}

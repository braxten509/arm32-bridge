//! `+[UIImage systemImageNamed:]`: symbol pictures by name, with a size and weight.
//!
//! Used by `super::register` through `super::pictures`. Uses `super::symbol_looks`, `graphics::drawing` for the
//! pictures, `core_data::string`, `shared::properties` and `apple_objects::runtime`.
//!
//! Main parts, in order: `named`, `variable`, `with_configuration`, and `is_symbol`.

use super::saved_pictures::BASELINE;
use super::symbol_looks;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{symbol_picture_in, SymbolLook};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::Id;

/// How far above a symbol's bottom the line lies that letters stand on, for each point of size.
const BASELINE_PART: f64 = 0.196;

/// The property for how much of a symbol lights up.
const VALUE: &str = "symbolVariableValue";

/// The symbol's picture, or 0 when Apple has none of that name: apps then show a picture of their own.
pub(super) fn named(name: Id, configuration: Id, value: Option<f64>) -> Id {
    if name == 0 {
        return 0;
    }
    let text = string::get(name);
    let look = symbol_looks::look_of(configuration);
    let points = look.points;
    let look = SymbolLook {
        points,
        weight: look.weight,
        colors: look.colors,
        value,
    };
    let picture = symbol_picture_in(&text, &look);
    if picture == 0 {
        crate::log!("no symbol called \"{text}\"");
        return 0;
    }
    property_set_object(picture, "symbolName", name);
    property_set_object(picture, "symbolConfiguration", configuration);
    property_set(picture, BASELINE, (points * BASELINE_PART).to_bits());
    if let Some(value) = value {
        property_set(picture, VALUE, value.to_bits());
    }
    picture
}

/// A symbol's picture in another size or weight; any other picture stays as it is.
pub(super) fn with_configuration(picture: Id, configuration: Id) -> Id {
    match property_get(picture, "symbolName") {
        Some(name) if name != 0 => {
            let old = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
            let value = property_get(picture, VALUE).map(f64::from_bits);
            named(name as Id, symbol_looks::over(old, configuration), value)
        }
        _ => counted::autorelease(counted::retain(picture)),
    }
}

pub(super) fn is_symbol(picture: Id) -> bool {
    property_get(picture, "symbolName").is_some_and(|name| name != 0)
}

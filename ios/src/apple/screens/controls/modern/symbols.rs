//! `+[UIImage systemImageNamed:]`: symbol pictures by name, with a size and weight.
//!
//! Used by `super::register` through `super::pictures`. Uses `super::symbol_looks`, `graphics::drawing` for the
//! pictures, `core_data::string`, `shared::properties` and `apple_objects::runtime`.
//!
//! Main parts, in order: `named`, `with_configuration`, and `is_symbol`.

use super::saved_pictures::BASELINE;
use super::symbol_looks;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{colored_symbol_picture, is_drawn_symbol, symbol_picture};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::Id;

/// How far above a symbol's bottom the line lies that letters stand on, for each point of size.
const BASELINE_PART: f64 = 0.196;

/// The symbol's picture, or 0 when Apple would know no such name either: one that no app asks for by mistake.
pub(super) fn named(name: Id, configuration: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let text = string::get(name);
    if text.is_empty() {
        return 0;
    }
    if !is_drawn_symbol(&text) {
        crate::log!("no drawing for the symbol \"{text}\": a ring stands in");
    }
    let look = symbol_looks::look_of(configuration);
    let points = look.points;
    let picture = match look.colors {
        None => symbol_picture(&text, points, look.weight),
        Some(colors) => colored_symbol_picture(&text, points, look.weight, colors),
    };
    if picture != 0 {
        property_set_object(picture, "symbolName", name);
        property_set_object(picture, "symbolConfiguration", configuration);
        property_set(picture, BASELINE, (points * BASELINE_PART).to_bits());
    }
    picture
}

/// A symbol's picture in another size or weight; any other picture stays as it is.
pub(super) fn with_configuration(picture: Id, configuration: Id) -> Id {
    match property_get(picture, "symbolName") {
        Some(name) if name != 0 => {
            let old = property_get(picture, "symbolConfiguration").unwrap_or(0) as Id;
            named(name as Id, symbol_looks::over(old, configuration))
        }
        _ => counted::autorelease(counted::retain(picture)),
    }
}

pub(super) fn is_symbol(picture: Id) -> bool {
    property_get(picture, "symbolName").is_some_and(|name| name != 0)
}

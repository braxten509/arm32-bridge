//! `+[UIImage systemImageNamed:]`: symbol pictures by name, with a size and weight.
//!
//! Used by `super::register` through `super::pictures`. Uses `graphics::drawing` for the pictures,
//! `core_data::string`, `shared::properties` and `apple_objects::runtime`.
//!
//! Main parts, in order: `named`, `with_configuration`, and `is_symbol`.

use super::saved_pictures::BASELINE;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{is_drawn_symbol, symbol_picture};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// The size a symbol has when nothing says another.
const USUAL_POINTS: f64 = 17.0;
/// How far above a symbol's bottom the line lies that letters stand on, for each point of size.
const BASELINE_PART: f64 = 0.196;
/// How thick lines are for `UIImageSymbolWeight` 1 to 9, regular being the fourth.
const WEIGHTS: [f64; 9] = [0.4, 0.55, 0.75, 1.0, 1.15, 1.3, 1.5, 1.75, 2.0];
/// `UIImageSymbolScale` small, medium and large.
const SCALES: [f64; 3] = [0.78, 1.0, 1.28];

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
    let (points, weight) = look(configuration);
    let picture = symbol_picture(&text, points, weight);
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
        Some(name) if name != 0 => named(name as Id, configuration),
        _ => counted::autorelease(counted::retain(picture)),
    }
}

pub(super) fn is_symbol(picture: Id) -> bool {
    property_get(picture, "symbolName").is_some_and(|name| name != 0)
}

/// Letters' size and lines' weight of a configuration.
fn look(configuration: Id) -> (f64, f64) {
    if configuration == 0 || !runtime::is_kind_of(configuration, runtime::class_named("UIImageSymbolConfiguration")) {
        return (USUAL_POINTS, 1.0);
    }
    let points = property_get(configuration, "pointSize").map_or(0.0, f64::from_bits);
    let points = if points > 0.0 { points } else { USUAL_POINTS };
    let whole = |key| property_get(configuration, key).map_or(0, |value| value as isize);
    let weight = usize::try_from(whole("weight") - 1)
        .ok()
        .and_then(|place| WEIGHTS.get(place))
        .copied()
        .unwrap_or(1.0);
    let scale = usize::try_from(whole("scale") - 1)
        .ok()
        .and_then(|place| SCALES.get(place))
        .copied()
        .unwrap_or(1.0);
    (points * scale, weight)
}

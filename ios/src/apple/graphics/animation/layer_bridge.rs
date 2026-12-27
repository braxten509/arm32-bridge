//! `CALayer` animation attachment methods and animated key-path accessors (`valueForKeyPath:`).
//!
//! Used by `super::register`, `graphics::layers` (`model_of`, `shown_value`), `crate::apple::screens::views`,
//! and tests. Uses `super::{query, running, values}`, `super::super::{drawing, layers}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: public `model_of` and `shown_value` helpers, `register`, and Objective-C
//! `CALayer` animation-list and key-path methods.

use super::super::geometry::{Point, Rect, Size};
use super::super::{drawing, layers};
use super::query::presented;
use super::running::{add, remove_where, running};
use super::values::{boxed_value, read_value, Shown, Value};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Reads `layer`'s own model properties for animation evaluation (view-backed layers omit `bounds`).
pub fn model_of(layer: Id) -> Shown {
    let model = Shown::new(
        layers::opacity(layer),
        layers::position(layer),
        layers::transform(layer),
        drawing::color_rgba(layers::background(layer)),
    );
    Shown {
        bounds: (layers::view_of(layer) == 0).then(|| layers::bounds(layer)),
        ..model
    }
}

/// Returns the currently presented value of `key` on `layer`, including running animations.
pub fn shown_value(layer: Id, key: &str) -> Option<Value> {
    presented(layer, model_of(layer)).get(key)
}

/// Attaches `CALayer` animation management and key-path Objective-C methods.
pub(super) fn register() {
    methods(
        runtime::class_named("CALayer"),
        &[
            ("addAnimation:forKey:", layer_add_animation as usize),
            ("removeAnimationForKey:", layer_remove_animation as usize),
            ("removeAllAnimations", layer_remove_all_animations as usize),
            ("animationForKey:", layer_animation_for_key as usize),
            ("animationKeys", layer_animation_keys as usize),
            ("valueForKeyPath:", layer_value_for_key_path as usize),
            ("setValue:forKeyPath:", layer_set_value_for_key_path as usize),
        ],
    );
}

extern "C" fn layer_add_animation(this: Id, _: Sel, animation: Id, key: Id) {
    add(this, animation, key);
}

pub(super) extern "C" fn layer_remove_animation(this: Id, _: Sel, key: Id) {
    let key = string::get(key);
    remove_where(|entry| entry.layer == this && entry.key.as_deref() == Some(key.as_str()));
}

pub(super) extern "C" fn layer_remove_all_animations(this: Id, _: Sel) {
    remove_where(|entry| entry.layer == this);
}

pub(super) extern "C" fn layer_animation_for_key(this: Id, _: Sel, key: Id) -> Id {
    let key = string::get(key);
    running()
        .iter()
        .find(|entry| entry.layer == this && entry.key.as_deref() == Some(key.as_str()))
        .map_or(0, |entry| entry.animation)
}

extern "C" fn layer_animation_keys(this: Id, _: Sel) -> Id {
    let keys: Vec<Id> = running()
        .iter()
        .filter(|entry| entry.layer == this)
        .filter_map(|entry| entry.key.as_deref().map(string::hand_out))
        .collect();
    if keys.is_empty() {
        0
    } else {
        collections::array_from(&keys)
    }
}

/// `valueForKeyPath:` on `CALayer`: handles Core Animation sub-paths (`transform.scale`, `position.x`),
/// falling back to dot-separated `valueForKey:` traversal.
extern "C" fn layer_value_for_key_path(this: Id, _: Sel, path: Id) -> Id {
    let name = string::get(path);
    if name.contains('.') {
        match model_of(this).get(&name) {
            Some(Value::Point(moved)) if name == "transform.translation" => {
                let size = Size {
                    width: moved.x,
                    height: moved.y,
                };
                return layers::boxed("valueWithCGSize:", size);
            }
            Some(value) => return boxed_value(value),
            None => {}
        }
    }
    let Some((first, rest)) = name.split_once('.') else {
        return runtime::send(this, "valueForKey:", &[path]);
    };
    let head = runtime::send(this, "valueForKey:", &[string::make(first)]);
    if head == 0 {
        0
    } else if let Some(numbers) = shape_numbers(head) {
        part_of(&numbers, rest)
    } else {
        runtime::send(head, "valueForKeyPath:", &[string::make(rest)])
    }
}

/// The numbers of a boxed point, size or rectangle.
fn shape_numbers(value: Id) -> Option<Vec<f64>> {
    match read_value(value)? {
        Value::Point(point) => Some(vec![point.x, point.y]),
        Value::Rect(rect) => Some(vec![rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]),
        _ => None,
    }
}

/// Where the part of a shape named `path` lies among its numbers.
fn place_of(count: usize, path: &str) -> Option<usize> {
    let places: &[&[&str]] = if count > 2 {
        &[&["origin.x"], &["origin.y"], &["size.width"], &["size.height"]]
    } else {
        &[&["x", "width"], &["y", "height"]]
    };
    places.iter().position(|names| names.contains(&path))
}

fn part_of(numbers: &[f64], path: &str) -> Id {
    match (path, numbers) {
        ("origin", &[x, y, _, _]) => layers::boxed("valueWithCGPoint:", Point { x, y }),
        ("size", &[_, _, width, height]) => layers::boxed("valueWithCGSize:", Size { width, height }),
        _ => place_of(numbers.len(), path).map_or(0, |place| collections::number_float(numbers[place])),
    }
}

/// How many numbers a rectangle is made of.
const RECT_NUMBERS: usize = 4;

/// Changes one part of the shape kept under `key`, leaving its other parts.
fn set_part(layer: Id, key: &str, path: &str, value: Id) -> bool {
    let kept = runtime::send(layer, "valueForKey:", &[string::make(key)]);
    let (Some(mut numbers), Some(new)) = (shape_numbers(kept), read_value(value)) else {
        return false;
    };
    match (path, new) {
        // Only a rectangle has an origin and a size.
        ("origin", Value::Point(point)) if numbers.len() == RECT_NUMBERS => {
            numbers[..2].copy_from_slice(&[point.x, point.y])
        }
        ("size", Value::Point(size)) if numbers.len() == RECT_NUMBERS => {
            numbers[2..].copy_from_slice(&[size.x, size.y])
        }
        (_, Value::Number(number)) => match place_of(numbers.len(), path) {
            Some(place) => numbers[place] = number,
            None => return false,
        },
        _ => return false,
    }
    let boxed = match numbers[..] {
        [x, y, width, height] => layers::boxed("valueWithCGRect:", Rect::new(x, y, width, height)),
        _ if key == "shadowOffset" => {
            let (width, height) = (numbers[0], numbers[1]);
            layers::boxed("valueWithCGSize:", Size { width, height })
        }
        _ => {
            let (x, y) = (numbers[0], numbers[1]);
            layers::boxed("valueWithCGPoint:", Point { x, y })
        }
    };
    runtime::send(layer, "setValue:forKey:", &[boxed, string::make(key)]);
    true
}

/// `setValue:forKeyPath:` on `CALayer`, matching [`layer_value_for_key_path`].
extern "C" fn layer_set_value_for_key_path(this: Id, _: Sel, value: Id, path: Id) {
    let name = string::get(path);
    if name.contains('.') {
        let mut shown = model_of(this);
        if let (Some(_), Some(new_value)) = (shown.get(&name), read_value(value)) {
            shown.set(&name, new_value);
            if name.starts_with("position") {
                layers::send_struct(this, "setPosition:", shown.position);
            } else {
                layers::send_struct(this, "setTransform:", shown.transform);
            }
            return;
        }
    }
    match name.split_once('.') {
        None => {
            runtime::send(this, "setValue:forKey:", &[value, path]);
        }
        Some((first, rest)) if set_part(this, first, rest, value) => {}
        Some((first, rest)) => {
            let head = runtime::send(this, "valueForKey:", &[string::make(first)]);
            if head != 0 {
                runtime::send(head, "setValue:forKeyPath:", &[value, string::make(rest)]);
            }
        }
    }
}

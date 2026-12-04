//! `CALayer` animation attachment methods and animated key-path accessors (`valueForKeyPath:`).
//!
//! Used by `super::register`, `graphics::layers` (`model_of`, `shown_value`), `crate::apple::screens::views`,
//! and tests. Uses `super::{query, running, values}`, `super::super::{drawing, layers}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: public `model_of` and `shown_value` helpers, `register`, and Objective-C
//! `CALayer` animation-list and key-path methods.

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
        .filter_map(|entry| entry.key.as_deref().map(string::make))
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
        if let Some(value) = model_of(this).get(&name) {
            return boxed_value(value);
        }
    }
    let Some((first, rest)) = name.split_once('.') else {
        return runtime::send(this, "valueForKey:", &[path]);
    };
    let head = runtime::send(this, "valueForKey:", &[string::make(first)]);
    if head == 0 {
        0
    } else {
        runtime::send(head, "valueForKeyPath:", &[string::make(rest)])
    }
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
        Some((first, rest)) => {
            let head = runtime::send(this, "valueForKey:", &[string::make(first)]);
            if head != 0 {
                runtime::send(head, "setValue:forKeyPath:", &[value, string::make(rest)]);
            }
        }
    }
}

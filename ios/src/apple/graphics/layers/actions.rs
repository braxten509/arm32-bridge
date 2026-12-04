//! Core Animation layer actions (`CAAction`) and implicit animations on property changes.
//!
//! Used by `super::register`, `super::geometry`, and `super::appearance` before and after animated
//! properties change. Uses `super::state`, `super::super::animation`, `crate::apple::core_data::{
//! collections, string}`, `crate::apple::services::small_classes`, `crate::apple::shared::{object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::apple::screens::views::will_change`.
//!
//! Main parts, in order: implicit-key list and style-chain constant, `Action` enum, `register`,
//! `begin_change` and `end_change` hooks, action lookup helpers, and Objective-C action methods.

use super::super::animation::{self, Value};
use super::state::{is_kind, read, view_of};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::will_change;
use crate::apple::services::small_classes;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Keys that automatically generate an implicit animation on committed standalone layers.
const IMPLICIT_KEYS: &[&str] = &["opacity", "position", "bounds", "transform", "backgroundColor"];
const MAX_STYLE_DEPTH: usize = 16;

/// Action resolved for a layer property change: an explicit `CAAction` object or an implicit ease.
pub(super) enum Action {
    Object(Id),
    Implicit(Value),
}

/// Registers `CALayer`'s action lookup methods and `actions` / `style` properties.
pub(super) fn register(layer: Class) {
    class_methods(layer, &[("defaultActionForKey:", layer_default_action as usize)]);
    methods(
        layer,
        &[
            ("actionForKey:", layer_action_for_key as usize),
            ("actions", layer_actions as usize),
            ("setActions:", layer_set_actions as usize),
            ("style", layer_style as usize),
            ("setStyle:", layer_set_style as usize),
        ],
    );
}

/// Resolves the action before `layer`'s property `key` mutates.
///
/// A view's layer notifies an open `UIView` animation block; a standalone layer looks up its action
/// unless the current `CATransaction` disables actions.
pub(super) fn begin_change(layer: Id, key: &'static str) -> Option<Action> {
    match view_of(layer) {
        0 if !small_classes::actions_disabled() => action_for(layer, key),
        0 => None,
        view => {
            will_change(view, key);
            None
        }
    }
}

/// Runs the resolved `action` after `layer`'s property `key` has been updated.
pub(super) fn end_change(layer: Id, key: &'static str, action: Option<Action>) {
    match action {
        None => {}
        Some(Action::Object(action_object)) => {
            if runtime::responds(action_object, "runActionForKey:object:arguments:") {
                runtime::send(
                    action_object,
                    "runActionForKey:object:arguments:",
                    &[string::make(key), layer, 0],
                );
            }
        }
        Some(Action::Implicit(from)) => {
            let animation_object = runtime::send(
                runtime::class_named("CABasicAnimation"),
                "animationWithKeyPath:",
                &[string::make(key)],
            );
            runtime::send(animation_object, "setFromValue:", &[animation::boxed_value(from)]);
            animation::add(layer, animation_object, string::make(key));
        }
    }
}

fn non_null(object: Id) -> Option<Id> {
    (object != 0 && !is_kind(object, "NSNull")).then_some(object)
}

/// Looks up `layer`'s action for `key` following Core Animation's search order.
///
/// Checks the delegate's `actionForLayer:forKey:`, the layer's `actions` dictionary, its `style`
/// chain, `+defaultActionForKey:`, and finally an implicit animation on committed layers. Returning
/// `NSNull` at any step suppresses the action.
fn action_for(layer: Id, key: &'static str) -> Option<Action> {
    let name = string::make(key);
    let delegate = property_get(layer, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "actionForLayer:forKey:") {
        let found = runtime::send(delegate, "actionForLayer:forKey:", &[layer, name]);
        if found != 0 {
            return non_null(found).map(Action::Object);
        }
    }
    let in_dictionary = |dictionary: Id| {
        if dictionary != 0 && collections::is_dictionary(dictionary) {
            collections::dictionary_get(dictionary, name)
        } else {
            0
        }
    };
    let found = in_dictionary(property_get(layer, "actions").unwrap_or(0) as Id);
    if found != 0 {
        return non_null(found).map(Action::Object);
    }
    let mut style = property_get(layer, "style").unwrap_or(0) as Id;
    for _ in 0..MAX_STYLE_DEPTH {
        if style == 0 || !collections::is_dictionary(style) {
            break;
        }
        let found = in_dictionary(collections::dictionary_get(style, string::make("actions")));
        if found != 0 {
            return non_null(found).map(Action::Object);
        }
        style = collections::dictionary_get(style, string::make("style"));
    }
    let class = lock().class_of(layer);
    let found = runtime::send(class, "defaultActionForKey:", &[name]);
    if found != 0 {
        return non_null(found).map(Action::Object);
    }
    if !read(layer, |state| state.committed) || !IMPLICIT_KEYS.contains(&key) {
        return None;
    }
    animation::shown_value(layer, key).map(Action::Implicit)
}

define_property!(layer_actions, layer_set_actions, "actions", id, 0);
define_property!(layer_style, layer_set_style, "style", id, 0);

extern "C" fn layer_action_for_key(this: Id, _: Sel, key: Id) -> Id {
    let key = string::get(key);
    match IMPLICIT_KEYS
        .iter()
        .find(|&&known_key| known_key == key)
        .map(|&known_key| action_for(this, known_key))
    {
        Some(Some(Action::Object(action_object))) => action_object,
        Some(Some(Action::Implicit(from))) => {
            let animation_object = runtime::send(
                runtime::class_named("CABasicAnimation"),
                "animationWithKeyPath:",
                &[string::make(&key)],
            );
            runtime::send(animation_object, "setFromValue:", &[animation::boxed_value(from)]);
            animation_object
        }
        _ => 0,
    }
}

extern "C" fn layer_default_action(_class: Class, _selector: Sel, _key: Id) -> Id {
    0
}

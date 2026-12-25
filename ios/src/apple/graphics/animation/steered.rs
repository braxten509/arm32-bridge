//! View animations that are steered from outside: held still at a value, or on their way between two.
//!
//! Used by `UIViewPropertyAnimator` (`crate::apple::screens::views`). Uses `super::{curves, objects, running, spring,
//! values}`, `super::super::layers`, `crate::apple::core_data::string` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `steer` and `stop_steering`.
//!
//! Unlike the animations of a block these stay until they are taken away, so nothing jumps back in between.

use super::super::layers;
use super::curves::make_curve;
use super::objects::{hold, set_number};
use super::running::{add, remove_where, ViewTiming};
use super::values::{boxed_value, Value};
use super::Curve;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};

/// Shows `key` of `layer` going from `from` to `to`, or at `from` while there is no `timing`.
pub fn steer(layer: Id, key: &str, from: Value, to: Value, timing: Option<ViewTiming>) {
    let spring = timing.and_then(|timing| timing.spring);
    let class = if spring.is_some() {
        "CASpringAnimation"
    } else {
        "CABasicAnimation"
    };
    let animation = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    let key = string::make(key);
    hold(animation, "keyPath", key);
    hold(animation, "fromValue", boxed_value(from));
    hold(animation, "fillMode", string::make("both"));
    set_number(animation, "removedOnCompletion", 0.0);
    let mut curve = Curve::LINEAR;
    if let Some(timing) = timing {
        hold(animation, "toValue", boxed_value(to));
        set_number(animation, "duration", timing.duration);
        let begin = layers::local_time(layer, timing.asked) + timing.delay;
        set_number(animation, "beginTime", begin);
        if spring.is_none() {
            curve = timing.curve;
        }
    } else {
        hold(animation, "toValue", boxed_value(from));
        set_number(animation, "duration", 1.0);
        set_number(animation, "speed", 0.0);
    }
    hold(
        animation,
        "timingFunction",
        make_curve(runtime::class_named("CAMediaTimingFunction"), curve),
    );
    if let Some(spring) = spring {
        spring.set_on(animation);
    }
    add(layer, animation, key);
}

/// Shows `key` of `layer` as it is set again.
pub fn stop_steering(layer: Id, key: &str) {
    remove_where(|entry| entry.layer == layer && entry.key.as_deref() == Some(key));
}

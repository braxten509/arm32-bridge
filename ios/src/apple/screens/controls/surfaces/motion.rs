//! Small layer animations that effects, hovering and symbols share.
//!
//! Used by `super::glass` and `screens::pointer`. Uses `core_data::{collections, string}`, `graphics::layers`,
//! `shared::counted` and `apple_objects::runtime`.
//!
//! Main parts, in order: `scale_layer`, `animate`, and `number`.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::layers::send_struct;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const PRESS_SECONDS: f64 = 0.18;
const KEY: &str = "gamebridgeScale";

/// Grows or shrinks a layer about its middle, staying at the new size while `hold`.
pub(crate) fn scale_layer(layer: Id, from: f64, to: f64, hold: bool) {
    runtime::send(layer, "removeAnimationForKey:", &[string::hand_out(KEY)]);
    let animation = animate("transform.scale", &[from, to], PRESS_SECONDS);
    if hold {
        runtime::send(animation, "setRemovedOnCompletion:", &[0]);
        runtime::send(animation, "setFillMode:", &[string::hand_out("forwards")]);
    }
    runtime::send(layer, "addAnimation:forKey:", &[animation, string::hand_out(KEY)]);
}

/// A key-frame animation of one number of a layer, not yet added to it.
pub(crate) fn animate(path: &str, values: &[f64], seconds: f64) -> Id {
    let class = runtime::class_named("CAKeyframeAnimation");
    let animation = runtime::send(class, "animationWithKeyPath:", &[string::hand_out(path)]);
    let numbers: Vec<Id> = values.iter().map(|&value| number(value)).collect();
    runtime::send(animation, "setValues:", &[collections::array_autoreleased(&numbers)]);
    send_struct(animation, "setDuration:", seconds);
    animation
}

/// An `NSNumber` that goes by itself.
pub(crate) fn number(value: f64) -> Id {
    counted::autorelease(collections::number_float(value))
}

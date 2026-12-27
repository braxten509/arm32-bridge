//! The system's labeled buttons, such as "Sign in with Apple" and "Add to Apple Wallet".
//!
//! Used by the AuthenticationServices and PassKit buttons. Uses `screens::controls`,
//! `graphics::layers`, `core_data::string` and `crate::apple::shared`.
//!
//! Main parts, in order: `define`, making a plain button underneath, the looks, the corner radius.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::color_of;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(crate) const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
pub(crate) const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// What a button says and how it is colored.
pub(crate) struct Looks {
    pub words: &'static str,
    pub background: [f64; 4],
    pub ink: [f64; 4],
    pub outlined: bool,
    pub radius: f64,
}

type FrameInit = extern "C" fn(Id, Sel, Rect) -> Id;

/// A button class of the system, built on `UIButton`, with a corner radius of its own.
pub(crate) fn define(name: &str) -> Class {
    let button = define_class(name, "UIButton", 8);
    methods(
        button,
        &[
            ("cornerRadius", corner_radius as usize),
            ("setCornerRadius:", set_corner_radius as usize),
        ],
    );
    button
}

/// Sets the button up as a plain `UIButton` of this frame.
pub(crate) fn start_frame(this: Id, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named("UIButton");
    let found = runtime::lock().lookup(parent, selector);
    match found {
        Some(implementation) => {
            let start: FrameInit = unsafe { std::mem::transmute::<usize, FrameInit>(implementation as usize) };
            start(this, selector, frame)
        }
        None => this,
    }
}

/// Puts the words and colors on a button, keeping a corner radius the game has set.
pub(crate) fn dress(button: Id, looks: &Looks) {
    let title = string::make(looks.words);
    runtime::send(button, "setTitle:forState:", &[title, 0]);
    counted::release(title);
    runtime::send(button, "setTitleColor:forState:", &[color_of(looks.ink), 0]);
    runtime::send(button, "setBackgroundColor:", &[color_of(looks.background)]);
    let layer = runtime::send(button, "layer", &[]);
    if looks.outlined {
        let edge = runtime::send(color_of(looks.ink), "CGColor", &[]);
        runtime::send(layer, "setBorderColor:", &[edge]);
        send_struct(layer, "setBorderWidth:", 1.0f64);
    }
    let radius = property_get(button, "cornerRadius").map_or(looks.radius, f64::from_bits);
    property_set(button, "cornerRadius", radius.to_bits());
    send_struct(layer, "setCornerRadius:", radius);
}

extern "C" fn corner_radius(this: Id, _: Sel) -> f64 {
    property_get(this, "cornerRadius").map_or(0.0, f64::from_bits)
}

extern "C" fn set_corner_radius(this: Id, _: Sel, radius: f64) {
    property_set(this, "cornerRadius", radius.to_bits());
    send_struct(runtime::send(this, "layer", &[]), "setCornerRadius:", radius);
}

//! The system's labeled buttons, such as "Sign in with Apple" and "Add to Apple Wallet".
//!
//! Used by the AuthenticationServices and PassKit buttons. Uses `screens::controls`,
//! `graphics::layers`, `core_data::string` and `crate::apple::shared`.
//!
//! The words are a label of the button's own, not a `UIButton` title, as these classes have no title.
//!
//! Main parts, in order: `define`, making a plain button underneath, the looks and words, size,
//! pressing, the corner radius.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::color_of;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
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

const WORDS_KEY: &str = "brandWords";
/// The room a button keeps above and below its words.
const ROOM_AROUND: f64 = 12.0;
const PRESSED_ALPHA: f64 = 0.5;
const CENTERED: usize = 1;
const STRETCHES_BOTH_WAYS: usize = 2 | 16;

/// A button class of the system, built on `UIButton`, with a corner radius of its own.
pub(crate) fn define(name: &str) -> Class {
    let button = define_class(name, "UIButton", 8);
    methods(
        button,
        &[
            ("cornerRadius", corner_radius as usize),
            ("setCornerRadius:", set_corner_radius as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("setHighlighted:", set_highlighted as usize),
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
    let words = string::make(looks.words);
    let label = words_label(button);
    runtime::send(label, "setText:", &[words]);
    runtime::send(label, "setTextColor:", &[color_of(looks.ink)]);
    runtime::send(button, "setAccessibilityLabel:", &[words]);
    counted::release(words);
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

/// The label that shows a button's words, made the first time it is needed.
fn words_label(button: Id) -> Id {
    if let Some(label) = property_get(button, WORDS_KEY) {
        return label as Id;
    }
    let label = runtime::send(runtime::class_named("UILabel"), "new", &[]);
    send_struct(label, "setFrame:", bounds_of(button));
    runtime::send(label, "setTextAlignment:", &[CENTERED]);
    runtime::send(label, "setAutoresizingMask:", &[STRETCHES_BOTH_WAYS]);
    runtime::send(button, "addSubview:", &[label]);
    property_set_object(button, WORDS_KEY, label);
    counted::release(label);
    label
}

fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    let Some(implementation) = runtime::imp_for(view, selector) else {
        return Rect::default();
    };
    let ask: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
    ask(view, selector)
}

extern "C" fn intrinsic_size(this: Id, _: Sel) -> Size {
    let label = words_label(this);
    let selector = runtime::sel("intrinsicContentSize");
    let Some(implementation) = runtime::imp_for(label, selector) else {
        return Size::default();
    };
    let ask: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
    let words = ask(label, selector);
    Size {
        width: words.width,
        height: words.height + ROOM_AROUND,
    }
}

extern "C" fn size_that_fits(this: Id, selector: Sel, _room: Size) -> Size {
    intrinsic_size(this, selector)
}

/// Pressed as any button, with the words faded while the finger is down.
extern "C" fn set_highlighted(this: Id, _: Sel, highlighted: u8) {
    let selector = runtime::sel("setHighlighted:");
    let parent = runtime::class_named("UIButton");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = found {
        let press: extern "C" fn(Id, Sel, u8) =
            unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, u8)>(implementation as usize) };
        press(this, selector, highlighted);
    }
    let alpha = if highlighted != 0 { PRESSED_ALPHA } else { 1.0 };
    send_struct(words_label(this), "setAlpha:", alpha);
}

extern "C" fn corner_radius(this: Id, _: Sel) -> f64 {
    property_get(this, "cornerRadius").map_or(0.0, f64::from_bits)
}

extern "C" fn set_corner_radius(this: Id, _: Sel, radius: f64) {
    property_set(this, "cornerRadius", radius.to_bits());
    send_struct(runtime::send(this, "layer", &[]), "setCornerRadius:", radius);
}

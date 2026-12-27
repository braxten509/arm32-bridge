//! Selection pieces for a program's own text: interaction, caret and handles, loupe, drop caret and sizing rule.
//!
//! Used by `controls::register` and `controls::labels`. Uses any `UITextInput` through its methods, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`, asking a text input where things are, and colors and boxes.

mod display;
mod drop_animator;
mod input_context;
mod interaction;
mod loupe;

pub(super) use input_context::roomier;

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{new_view_named, set_float_of, set_frame};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    display::register();
    interaction::register();
    loupe::register();
    drop_animator::register();
    input_context::register();
}

/// The box of the caret at a position, in the input's own places.
fn caret_rect(input: Id, position: Id) -> Rect {
    let selector = runtime::sel("caretRectForPosition:");
    match runtime::imp_for(input, selector).filter(|_| input != 0 && position != 0) {
        // `-caretRectForPosition:` takes a position and answers a box.
        Some(found) => {
            let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
            ask(input, selector, position)
        }
        None => Rect::default(),
    }
}

/// The position nearest to a point of the input, or 0.
fn closest_position(input: Id, point: Point) -> Id {
    let selector = runtime::sel("closestPositionToPoint:");
    match runtime::imp_for(input, selector).filter(|_| input != 0) {
        // `-closestPositionToPoint:` takes a point and answers a position.
        Some(found) => {
            let ask: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(found) };
            ask(input, selector, point)
        }
        None => 0,
    }
}

/// A box of one view in another view's places.
fn convert_box(rect: Rect, from: Id, to: Id) -> Rect {
    let selector = runtime::sel("convertRect:toView:");
    match runtime::imp_for(from, selector).filter(|_| from != to && to != 0) {
        // `-convertRect:toView:` takes a box and a view and answers a box.
        Some(found) => {
            let convert: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(found) };
            convert(from, selector, rect, to)
        }
        None => rect,
    }
}

/// The color selections and carets of a view are drawn in.
fn tint_of(view: Id) -> Id {
    let tint = match view {
        0 => 0,
        view => runtime::send(view, "tintColor", &[]),
    };
    match tint {
        0 => runtime::send(runtime::class_named("UIColor"), "systemBlueColor", &[]),
        tint => tint,
    }
}

/// A plain view of one color at a place inside `holder`, returned unowned.
fn block(holder: Id, place: Rect, color: Id, corner: f64) -> Id {
    let view = new_view_named("UIView", place);
    set_frame(view, place);
    runtime::send(view, "setBackgroundColor:", &[color]);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    if corner > 0.0 {
        set_float_of(runtime::send(view, "layer", &[]), "setCornerRadius:", corner);
    }
    runtime::send(holder, "addSubview:", &[view]);
    crate::apple::shared::counted::release(view);
    view
}

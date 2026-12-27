//! `UITextCursorDropPositionAnimator`: moving a caret to where something dragged would be dropped.
//!
//! Used by `super::register`. Uses `super`'s geometry, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, animating, and the three methods.

use super::{caret_rect, convert_box};
use crate::apple::screens::controls::helpers::{get_id, set_float_of, set_frame};
use crate::apple::shared::answer_blocks::repeating_block;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

const SECONDS: f64 = 0.15;

pub(super) fn register() {
    let class = define_class("UITextCursorDropPositionAnimator", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithTextCursorView:textInput:", init as usize),
            ("cursorView", cursor_view as usize),
            ("textInput", text_input as usize),
            ("placeCursorAtPosition:animated:", place as usize),
            ("setCursorVisible:animated:", set_visible as usize),
            ("animateAlongsideChanges:completion:", alongside as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, cursor: Id, input: Id) -> Id {
    property_set(this, "cursorView", cursor as u64);
    property_set(this, "textInput", input as u64);
    this
}

extern "C" fn cursor_view(this: Id, _: Sel) -> Id {
    get_id(this, "cursorView")
}

extern "C" fn text_input(this: Id, _: Sel) -> Id {
    get_id(this, "textInput")
}

/// `+[UIView animateWithDuration:animations:completion:]` with blocks as they are; 0 for no completion.
fn animate(changes: usize, completion: usize) {
    let class = runtime::class_named("UIView");
    let selector = runtime::sel("animateWithDuration:animations:completion:");
    if let Some(found) = runtime::imp_for(class, selector) {
        // The method takes a number and two blocks.
        let run: extern "C" fn(Id, Sel, f64, usize, usize) = unsafe { std::mem::transmute(found) };
        run(class, selector, SECONDS, changes, completion);
    }
}

/// Runs a change at once or over a moment.
fn change(animated: bool, work: impl Fn() + Send + 'static) {
    if !animated {
        work();
        return;
    }
    let changes = repeating_block(Box::new(work));
    animate(changes, 0);
    crate::apple_system::mach::block_release(changes as *mut _);
}

extern "C" fn place(this: Id, selector: Sel, position: Id, animated: bool) {
    let (cursor, input) = (cursor_view(this, selector), text_input(this, selector));
    if cursor == 0 || input == 0 {
        return;
    }
    let holder = runtime::send(cursor, "superview", &[]);
    let frame = convert_box(caret_rect(input, position), input, holder);
    change(animated, move || set_frame(cursor, frame));
}

extern "C" fn set_visible(this: Id, selector: Sel, visible: bool, animated: bool) {
    let cursor = cursor_view(this, selector);
    if cursor != 0 {
        let alpha = if visible { 1.0 } else { 0.0 };
        change(animated, move || set_float_of(cursor, "setAlpha:", alpha));
    }
}

extern "C" fn alongside(_: Id, _: Sel, changes: usize, completion: usize) {
    if changes == 0 {
        let nothing = repeating_block(Box::new(|| {}));
        animate(nothing, completion);
        crate::apple_system::mach::block_release(nothing as *mut _);
    } else {
        animate(changes, completion);
    }
}

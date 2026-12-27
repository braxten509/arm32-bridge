//! `ASAuthorizationAppleIDButton`: the "Sign in with Apple" button, drawn with its words and colors.
//!
//! Used by `super::register`. Uses `services::branded_buttons` and `crate::apple::shared`. Tapping it
//! does what the game attached to it; signing in then fails as `super::controller` says.
//!
//! Main parts, in order: `register`, the initializers and the looks.

use crate::apple::graphics::geometry::Rect;
use crate::apple::services::branded_buttons::{self, Looks, BLACK, WHITE};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `ASAuthorizationAppleIDButtonStyle`: white, outlined white, or black.
const STYLE_WHITE_OUTLINE: isize = 1;
const STYLE_BLACK: isize = 2;

pub(super) fn register() {
    let button = branded_buttons::define("ASAuthorizationAppleIDButton");
    methods(
        button,
        &[
            ("init", init as usize),
            ("initWithFrame:", init_with_frame as usize),
            (
                "initWithAuthorizationButtonType:authorizationButtonStyle:",
                init_with as usize,
            ),
            ("awakeFromNib", awake as usize),
        ],
    );
    class_methods(button, &[("buttonWithType:style:", button_with as usize)]);
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let button = branded_buttons::start_frame(this, frame);
    dress(button, 0, STYLE_BLACK);
    button
}

extern "C" fn init(this: Id, selector: Sel) -> Id {
    init_with_frame(this, selector, Rect::default())
}

extern "C" fn init_with(this: Id, _: Sel, kind: isize, style: isize) -> Id {
    let button = branded_buttons::start_frame(this, Rect::default());
    dress(button, kind, style);
    button
}

extern "C" fn button_with(this: Class, selector: Sel, kind: isize, style: isize) -> Id {
    let button = init_with(runtime::alloc_instance(this), selector, kind, style);
    counted::autorelease(button)
}

/// A button from a nib or storyboard gets the usual looks.
extern "C" fn awake(this: Id, _: Sel) {
    dress(this, 0, STYLE_BLACK);
}

fn dress(button: Id, kind: isize, style: isize) {
    // `ASAuthorizationAppleIDButtonType`: sign in, continue, sign up.
    let words = match kind {
        1 => "Continue with Apple",
        2 => "Sign up with Apple",
        _ => "Sign in with Apple",
    };
    let (background, ink) = if style == STYLE_BLACK {
        (BLACK, WHITE)
    } else {
        (WHITE, BLACK)
    };
    let looks = Looks {
        words,
        background,
        ink,
        outlined: style == STYLE_WHITE_OUTLINE,
        radius: 6.0,
    };
    branded_buttons::dress(button, &looks);
}

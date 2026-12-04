//! `UIColor` stand-in storing RGBA channels and providing Apple's named color constructors.
//!
//! Used by `views::mod` (`register`) and `graphics::drawing` (which reads the inline
//! `[f64; 4]` payload at offset `8`). Uses `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, `register`, RGBA allocation helper, named-color
//! table macro, and Objective-C methods.

use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const COLOR_INSTANCE_SIZE: usize = 40;
const COLOR_CHANNELS_OFFSET: usize = 8;

/// Defines `UIColor` with RGBA, grayscale, named color constructors, and `-CGColor`.
pub(super) fn register() {
    let color_class = define_class("UIColor", "NSObject", COLOR_INSTANCE_SIZE);
    class_methods(
        color_class,
        &[
            ("colorWithRed:green:blue:alpha:", color_rgba as usize),
            ("colorWithWhite:alpha:", color_white_alpha as usize),
        ],
    );
    class_methods(color_class, &named_colors());
    methods(color_class, &[("CGColor", color_cg as usize)]);
}

fn color(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("UIColor"));
    unsafe { *((object + COLOR_CHANNELS_OFFSET) as *mut [f64; 4]) = [red, green, blue, alpha] };
    object
}

extern "C" fn color_rgba(_class: Class, _selector: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    color(red, green, blue, alpha)
}

extern "C" fn color_white_alpha(_class: Class, _selector: Sel, white: f64, alpha: f64) -> Id {
    color(white, white, white, alpha)
}

// UIKit's named colours (+blackColor and so on), with Apple's values.
macro_rules! named_colors {
    ($($function:ident $selector:literal [$red:expr, $green:expr, $blue:expr, $alpha:expr]),* $(,)?) => {
        $(extern "C" fn $function(_class: Class, _selector: Sel) -> Id {
            color($red, $green, $blue, $alpha)
        })*
        fn named_colors() -> Vec<(&'static str, usize)> {
            vec![$(($selector, $function as usize)),*]
        }
    };
}

named_colors! {
    color_black "blackColor" [0.0, 0.0, 0.0, 1.0],
    color_dark_gray "darkGrayColor" [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 1.0],
    color_light_gray "lightGrayColor" [2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0],
    color_white "whiteColor" [1.0, 1.0, 1.0, 1.0],
    color_gray "grayColor" [0.5, 0.5, 0.5, 1.0],
    color_red "redColor" [1.0, 0.0, 0.0, 1.0],
    color_green "greenColor" [0.0, 1.0, 0.0, 1.0],
    color_blue "blueColor" [0.0, 0.0, 1.0, 1.0],
    color_cyan "cyanColor" [0.0, 1.0, 1.0, 1.0],
    color_yellow "yellowColor" [1.0, 1.0, 0.0, 1.0],
    color_magenta "magentaColor" [1.0, 0.0, 1.0, 1.0],
    color_orange "orangeColor" [1.0, 0.5, 0.0, 1.0],
    color_purple "purpleColor" [0.5, 0.0, 0.5, 1.0],
    color_brown "brownColor" [0.6, 0.4, 0.2, 1.0],
    color_clear "clearColor" [0.0, 0.0, 0.0, 0.0],
}

extern "C" fn color_cg(this: Id, _selector: Sel) -> Id {
    this
}

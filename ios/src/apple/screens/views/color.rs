//! `UIColor` stand-in storing RGBA channels and providing Apple's named color constructors.
//!
//! Used by `views::mod` (`register`) and `graphics::drawing` (which reads the inline
//! `[f64; 4]` payload at offset `8`, and the gray mark behind it). Uses `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, `register`, RGBA allocation helper, named-color
//! table macro, and Objective-C methods.

use std::sync::OnceLock;

use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The class, the four numbers, and whether it is a gray.
pub(in crate::apple::screens) const COLOR_INSTANCE_SIZE: usize = 48;
const COLOR_CHANNELS_OFFSET: usize = 8;
const GRAY_MARK_OFFSET: usize = 40;

/// Defines `UIColor` with RGBA, grayscale, named color constructors, and `-CGColor`.
pub(super) fn register() {
    let color_class = define_class("UIColor", "NSObject", COLOR_INSTANCE_SIZE);
    let picture = crate::apple::graphics::drawing::color_with_pattern_image;
    class_methods(color_class, &[("colorWithPatternImage:", picture as usize)]);
    let picture = crate::apple::graphics::drawing::init_with_pattern_image;
    methods(color_class, &[("initWithPatternImage:", picture as usize)]);
    class_methods(
        color_class,
        &[
            ("colorWithRed:green:blue:alpha:", color_rgba as usize),
            ("colorWithWhite:alpha:", color_white_alpha as usize),
        ],
    );
    class_methods(color_class, &named_colors());
    methods(color_class, &[("CGColor", color_cg as usize)]);
    super::color_parts::register(color_class);
}

pub(in crate::apple::screens) fn is_named_color(name: &str) -> bool {
    named_colors().iter().any(|(selector, _)| *selector == name)
}

/// The red, green, blue and alpha of a color, for reading and for filling in a new one.
pub(super) fn channels(color: Id) -> &'static mut [f64; 4] {
    unsafe { &mut *((color + COLOR_CHANNELS_OFFSET) as *mut [f64; 4]) }
}

/// Whether a color was made as a gray: Apple then tells it in two numbers, how white and how opaque.
pub(crate) fn is_gray(color: Id) -> bool {
    unsafe { *((color + GRAY_MARK_OFFSET) as *const u64) != 0 }
}

pub(crate) fn mark_gray(color: Id, is_gray: bool) {
    unsafe { *((color + GRAY_MARK_OFFSET) as *mut u64) = u64::from(is_gray) };
}

/// A gray, as `colorWithWhite:alpha:` makes it.
pub(crate) fn gray(white: f64, alpha: f64) -> Id {
    let object = color(white, white, white, alpha);
    mark_gray(object, true);
    object
}

pub fn color(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("UIColor"));
    *channels(object) = [red, green, blue, alpha];
    object
}

extern "C" fn color_rgba(_class: Class, _selector: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    color(red, green, blue, alpha)
}

extern "C" fn color_white_alpha(_class: Class, _selector: Sel, white: f64, alpha: f64) -> Id {
    gray(white, alpha)
}

// UIKit's named colours (+blackColor and so on), with Apple's values.
macro_rules! named_colors {
    ($($function:ident $selector:literal [$red:expr, $green:expr, $blue:expr, $alpha:expr]),* $(,)?) => {
        $(extern "C" fn $function(_class: Class, _selector: Sel) -> Id {
            // One object for each name, so that games may compare them by address.
            static COLOR: OnceLock<Id> = OnceLock::new();
            *COLOR.get_or_init(|| {
                // On an iPhone every one of these without a tint is a gray.
                if $red == $green && $green == $blue {
                    gray($red, $alpha)
                } else {
                    color($red, $green, $blue, $alpha)
                }
            })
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
    // System colours, with the values of iOS 7 and later (where the old textured backgrounds
    // became plain colours).
    color_light_text "lightTextColor" [1.0, 1.0, 1.0, 0.6],
    color_dark_text "darkTextColor" [0.0, 0.0, 0.0, 1.0],
    color_group_table_background "groupTableViewBackgroundColor" [242.0 / 255.0, 242.0 / 255.0, 247.0 / 255.0, 1.0],
    color_scroll_view_background "scrollViewTexturedBackgroundColor" [111.0 / 255.0, 113.0 / 255.0, 121.0 / 255.0, 1.0],
    color_flipside_background "viewFlipsideBackgroundColor" [31.0 / 255.0, 33.0 / 255.0, 36.0 / 255.0, 1.0],
    color_under_page_background "underPageBackgroundColor" [181.0 / 255.0, 183.0 / 255.0, 189.0 / 255.0, 1.0],
}

extern "C" fn color_cg(this: Id, _selector: Sel) -> Id {
    this
}

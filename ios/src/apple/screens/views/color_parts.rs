//! `UIColor` made from, changed by, and taken apart into its parts.
//!
//! Used by `super::color::register`. Uses `super::color` (`channels`, `color`),
//! `crate::apple::shared::{object, properties}`, `asset_packs::standard_from_wide` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, hue conversion both ways, constructors, and the getters,
//! which fill in what the caller asks for.

use super::color::{channels, color, is_gray, mark_gray};
use crate::apple::core_data::collections::general_text;
use crate::apple::core_data::string;
use crate::apple::graphics::asset_packs::standard_from_wide;
use crate::apple::graphics::drawing::{is_gray_color, straight_pixels};
use crate::apple::graphics::layers::is_kind;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Adds the methods to `UIColor`.
pub(super) fn register(class: Class) {
    class_methods(
        class,
        &[
            ("colorWithHue:saturation:brightness:alpha:", with_hue as usize),
            ("colorWithDisplayP3Red:green:blue:alpha:", with_wide_display as usize),
            ("colorWithCGColor:", with_core_color as usize),
            ("colorWithDynamicProvider:", with_provider as usize),
            ("colorWithPatternImage:", with_pattern_image as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithRed:green:blue:alpha:", init_with_red as usize),
            ("initWithWhite:alpha:", init_with_white as usize),
            ("initWithHue:saturation:brightness:alpha:", init_with_hue as usize),
            ("initWithDisplayP3Red:green:blue:alpha:", init_with_wide_red as usize),
            ("initWithCGColor:", init_with_core_color as usize),
            ("initWithPatternImage:", init_with_pattern_image as usize),
            ("colorWithAlphaComponent:", with_alpha as usize),
            ("resolvedColorWithTraitCollection:", resolved as usize),
            ("getRed:green:blue:alpha:", get_red as usize),
            ("getWhite:alpha:", get_white as usize),
            ("getHue:saturation:brightness:alpha:", get_hue as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
}

/// How much of a color's light each channel gives, and the numbers of the sRGB curve.
const LIGHT_SHARES: [f64; 3] = [0.2225, 0.7169, 0.0606];
const DARK_NUMBER: f64 = 0.04045;
const DARK_SLOPE: f64 = 12.92;
const CURVE_OFFSET: f64 = 0.055;
const CURVE_POWER: f64 = 2.4;

/// How many digits of a number a description shows.
const PRINTED_DIGITS: i32 = 6;

// ----- Hue, saturation and brightness -----

fn from_hue(hue: f64, saturation: f64, brightness: f64) -> [f64; 3] {
    if hue < 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let sector = hue.rem_euclid(1.0) * 6.0;
    let saturation = saturation.clamp(0.0, 1.0);
    // How far each channel is from full: 0 at its own hue, 1 on the other side of the circle.
    [5.0, 3.0, 1.0].map(|shift: f64| {
        let place = (shift + sector) % 6.0;
        let distance = place.min(4.0 - place).clamp(0.0, 1.0);
        brightness * (1.0 - saturation * distance)
    })
}

fn to_hue([red, green, blue]: [f64; 3]) -> [f64; 3] {
    let most = red.max(green).max(blue);
    let spread = most - red.min(green).min(blue);
    if spread <= 0.0 {
        return [0.0, 0.0, most];
    }
    let sector = if most == red {
        ((green - blue) / spread).rem_euclid(6.0)
    } else if most == green {
        (blue - red) / spread + 2.0
    } else {
        (red - green) / spread + 4.0
    };
    let saturation = if most > 0.0 { spread / most } else { 0.0 };
    [sector / 6.0, saturation, most]
}

// ----- Constructors -----

extern "C" fn with_hue(_: Class, _: Sel, hue: f64, saturation: f64, brightness: f64, alpha: f64) -> Id {
    let [red, green, blue] = from_hue(hue, saturation, brightness);
    color(red, green, blue, alpha)
}

/// The same shade in sRGB numbers, which reach past 0 and 1 for shades only a wide screen has.
extern "C" fn with_wide_display(_: Class, _: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    let [red, green, blue] = standard_from_wide([red, green, blue]);
    color(red, green, blue, alpha)
}

extern "C" fn init_with_wide_red(this: Id, _: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    let [red, green, blue] = standard_from_wide([red, green, blue]);
    fill(this, [red, green, blue, alpha])
}

/// `CGColor` and `UIColor` are the same object here.
extern "C" fn with_core_color(_: Class, _: Sel, core: Id) -> Id {
    core
}

extern "C" fn init_with_core_color(this: Id, _: Sel, core: Id) -> Id {
    match core {
        0 => 0,
        _ => {
            let is_gray = is_gray_color(core);
            fill_as(this, *channels(core), is_gray)
        }
    }
}

/// A color that tiles a picture. A color here is one flat color, so it is the picture's average.
extern "C" fn init_with_pattern_image(this: Id, _: Sel, image: Id) -> Id {
    let picture = if image == 0 {
        0
    } else {
        runtime::send(image, "CGImage", &[])
    };
    let pixels = straight_pixels(picture).unwrap_or_default();
    fill(this, average_color(&pixels))
}

extern "C" fn with_pattern_image(class: Class, selector: Sel, image: Id) -> Id {
    init_with_pattern_image(runtime::alloc_instance(class), selector, image)
}

/// The average of straight RGBA `pixels`, where see-through pixels count for less.
fn average_color(pixels: &[u8]) -> [f64; 4] {
    let full = f64::from(u8::MAX);
    let (mut sums, mut opacity) = ([0.0; 3], 0.0);
    for pixel in pixels.chunks_exact(4) {
        let alpha = f64::from(pixel[3]) / full;
        for (sum, &channel) in sums.iter_mut().zip(pixel) {
            *sum += f64::from(channel) / full * alpha;
        }
        opacity += alpha;
    }
    if opacity == 0.0 {
        return [0.0; 4];
    }
    let [red, green, blue] = sums.map(|sum| sum / opacity);
    [red, green, blue, opacity / (pixels.len() / 4) as f64]
}

/// The block is asked for each look something is drawn in.
extern "C" fn with_provider(_: Class, _: Sel, provider: usize) -> Id {
    if provider == 0 {
        return 0;
    }
    counted::autorelease(crate::apple::screens::traits::make_dynamic(provider))
}

fn fill(this: Id, values: [f64; 4]) -> Id {
    fill_as(this, values, false)
}

fn fill_as(this: Id, values: [f64; 4], is_gray: bool) -> Id {
    if this != 0 {
        *channels(this) = values;
        mark_gray(this, is_gray);
    }
    this
}

extern "C" fn init_with_red(this: Id, _: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    fill(this, [red, green, blue, alpha])
}

extern "C" fn init_with_white(this: Id, _: Sel, white: f64, alpha: f64) -> Id {
    fill_as(this, [white, white, white, alpha], true)
}

extern "C" fn init_with_hue(this: Id, _: Sel, hue: f64, saturation: f64, brightness: f64, alpha: f64) -> Id {
    let [red, green, blue] = from_hue(hue, saturation, brightness);
    fill(this, [red, green, blue, alpha])
}

extern "C" fn with_alpha(this: Id, _: Sel, alpha: f64) -> Id {
    let [red, green, blue, _] = *channels(this);
    let made = color(red, green, blue, alpha);
    mark_gray(made, is_gray_color(this));
    made
}

extern "C" fn resolved(this: Id, _: Sel, _traits: Id) -> Id {
    this
}

// ----- Getters -----

/// Stores each value where the caller has room for it.
fn hand_over<const COUNT: usize>(values: [f64; COUNT], places: [*mut f64; COUNT]) -> bool {
    for (value, place) in values.into_iter().zip(places) {
        if !place.is_null() {
            unsafe { *place = value };
        }
    }
    true
}

extern "C" fn get_red(this: Id, _: Sel, red: *mut f64, green: *mut f64, blue: *mut f64, alpha: *mut f64) -> bool {
    hand_over(*channels(this), [red, green, blue, alpha])
}

extern "C" fn get_white(this: Id, _: Sel, white: *mut f64, alpha: *mut f64) -> bool {
    let [red, green, blue, opacity] = *channels(this);
    hand_over([brightness_of([red, green, blue]), opacity], [white, alpha])
}

/// The gray that looks as bright as a color: its light is added up, not its numbers.
fn brightness_of([red, green, blue]: [f64; 3]) -> f64 {
    if red == green && green == blue {
        return red;
    }
    let light: f64 = [red, green, blue]
        .iter()
        .zip(LIGHT_SHARES)
        .map(|(&number, share)| share * to_light(number))
        .sum();
    from_light(light)
}

/// How much light an sRGB number stands for; below zero the curve is mirrored.
fn to_light(number: f64) -> f64 {
    let size = number.abs();
    let light = if size <= DARK_NUMBER {
        size / DARK_SLOPE
    } else {
        ((size + CURVE_OFFSET) / (1.0 + CURVE_OFFSET)).powf(CURVE_POWER)
    };
    light.copysign(number)
}

fn from_light(light: f64) -> f64 {
    let size = light.abs();
    let number = if size <= DARK_NUMBER / DARK_SLOPE {
        size * DARK_SLOPE
    } else {
        (1.0 + CURVE_OFFSET) * size.powf(1.0 / CURVE_POWER) - CURVE_OFFSET
    };
    number.copysign(light)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || (is_kind(other, "UIColor") && *channels(this) == *channels(other) && is_gray(this) == is_gray(other))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    // Adding zero makes one zero of the two, which count as equal.
    channels(this).iter().fold(0, |sum: usize, number| {
        sum.rotate_left(7) ^ (number + 0.0).to_bits() as usize
    })
}

/// The color space and the numbers, as an iPhone prints them.
extern "C" fn description(this: Id, _: Sel) -> Id {
    let [red, green, blue, alpha] = channels(this).map(|number| general_text(number, PRINTED_DIGITS));
    string::make(&if is_gray(this) {
        format!("UIExtendedGrayColorSpace {red} {alpha}")
    } else {
        format!("UIExtendedSRGBColorSpace {red} {green} {blue} {alpha}")
    })
}

extern "C" fn get_hue(
    this: Id,
    _: Sel,
    hue: *mut f64,
    saturation: *mut f64,
    brightness: *mut f64,
    alpha: *mut f64,
) -> bool {
    let [red, green, blue, opacity] = *channels(this);
    let [h, s, b] = to_hue([red, green, blue]);
    hand_over([h, s, b, opacity], [hue, saturation, brightness, alpha])
}

//! The `CIColor` and `CIVector` value classes, and the `UIColor` methods that take a `CIColor`.
//!
//! Used by `super::register`; `super::{image, filter}` read and make their values. Uses `super`'s
//! object helpers, `drawing`'s colors, `geometry`, `core_data::string` and the object runtime.
//!
//! Main parts, in order: public readers and makers, `register`, `CIColor` methods, `CIVector`
//! methods, and text helpers.

use std::sync::Arc;

use super::{adopt, copy_is_self, counted_class, make, payload, Payload};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{color_rgba, make_color, space_of, Space};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The components of a `CIColor`; `None` for anything else.
pub(super) fn rgba_of(object: Id) -> Option<[f64; 4]> {
    match payload(object)? {
        Payload::Color(rgba) => Some(*rgba),
        _ => None,
    }
}

/// The values of a `CIVector`; `None` for anything else.
pub(super) fn values_of(object: Id) -> Option<Arc<Vec<f64>>> {
    match payload(object)? {
        Payload::Vector(values) => Some(values),
        _ => None,
    }
}

/// An autoreleased `CIColor`.
pub(super) fn new_color(rgba: [f64; 4]) -> Id {
    let class = runtime::class_named("CIColor");
    counted::autorelease(make(class, Payload::Color(Arc::new(rgba))))
}

/// An autoreleased `CIVector`.
pub(super) fn new_vector(values: &[f64]) -> Id {
    let class = runtime::class_named("CIVector");
    counted::autorelease(make(class, Payload::Vector(Arc::new(values.to_vec()))))
}

pub(super) fn register() {
    register_color();
    register_vector();
    let ui_color = runtime::class_named("UIColor");
    class_methods(ui_color, &[("colorWithCIColor:", ui_color_with_color as usize)]);
    methods(
        ui_color,
        &[
            ("initWithCIColor:", ui_color_init_with_color as usize),
            ("CIColor", ui_color_as_color as usize),
        ],
    );
}

fn register_color() {
    let class = counted_class("CIColor");
    class_methods(
        class,
        &[
            ("colorWithCGColor:", color_with_color as usize),
            ("colorWithRed:green:blue:", color_with_red as usize),
            ("colorWithRed:green:blue:alpha:", color_with_red_alpha as usize),
            ("colorWithRed:green:blue:colorSpace:", color_with_red_space as usize),
            (
                "colorWithRed:green:blue:alpha:colorSpace:",
                color_with_red_alpha_space as usize,
            ),
            ("colorWithString:", color_with_string as usize),
            ("blackColor", black as usize),
            ("whiteColor", white as usize),
            ("grayColor", gray as usize),
            ("redColor", red as usize),
            ("greenColor", green as usize),
            ("blueColor", blue as usize),
            ("cyanColor", cyan as usize),
            ("magentaColor", magenta as usize),
            ("yellowColor", yellow as usize),
            ("clearColor", clear as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithCGColor:", init_with_color as usize),
            // `UIColor` and `CGColor` share a layout here.
            ("initWithColor:", init_with_color as usize),
            ("initWithRed:green:blue:", init_with_red as usize),
            ("initWithRed:green:blue:alpha:", init_with_red_alpha as usize),
            ("initWithRed:green:blue:colorSpace:", init_with_red_space as usize),
            (
                "initWithRed:green:blue:alpha:colorSpace:",
                init_with_red_alpha_space as usize,
            ),
            ("red", component_red as usize),
            ("green", component_green as usize),
            ("blue", component_blue as usize),
            ("alpha", component_alpha as usize),
            ("numberOfComponents", component_count as usize),
            ("components", components as usize),
            ("colorSpace", color_space as usize),
            ("stringRepresentation", color_text as usize),
            ("description", color_description as usize),
            ("isEqual:", color_equal as usize),
            ("hash", color_hash as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
}

fn register_vector() {
    let class = counted_class("CIVector");
    class_methods(
        class,
        &[
            ("vectorWithX:", vector_with_x as usize),
            ("vectorWithX:Y:", vector_with_two as usize),
            ("vectorWithX:Y:Z:", vector_with_three as usize),
            ("vectorWithX:Y:Z:W:", vector_with_four as usize),
            ("vectorWithValues:count:", vector_with_values as usize),
            ("vectorWithCGPoint:", vector_with_point as usize),
            ("vectorWithCGRect:", vector_with_rect as usize),
            ("vectorWithCGAffineTransform:", vector_with_transform as usize),
            ("vectorWithString:", vector_with_string as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithX:", vector_init_x as usize),
            ("initWithX:Y:", vector_init_two as usize),
            ("initWithX:Y:Z:", vector_init_three as usize),
            ("initWithX:Y:Z:W:", vector_init_four as usize),
            ("initWithValues:count:", vector_init_values as usize),
            ("initWithCGPoint:", vector_init_point as usize),
            ("initWithCGRect:", vector_init_rect as usize),
            ("initWithCGAffineTransform:", vector_init_transform as usize),
            ("initWithString:", vector_init_string as usize),
            ("X", vector_x as usize),
            ("Y", vector_y as usize),
            ("Z", vector_z as usize),
            ("W", vector_w as usize),
            ("count", vector_count as usize),
            ("valueAtIndex:", vector_value_at as usize),
            ("CGPointValue", vector_point as usize),
            ("CGRectValue", vector_rect as usize),
            ("CGAffineTransformValue", vector_transform as usize),
            ("stringRepresentation", vector_text as usize),
            ("description", vector_text as usize),
            ("isEqual:", vector_equal as usize),
            ("hash", vector_hash as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
}

fn color_object(class: Class, rgba: [f64; 4]) -> Id {
    counted::autorelease(make(class, Payload::Color(Arc::new(rgba))))
}

fn set_color(this: Id, rgba: [f64; 4]) -> Id {
    adopt(this, Payload::Color(Arc::new(rgba)))
}

/// Components given in `space`: a gray space repeats its first value.
fn in_space(red: f64, green: f64, blue: f64, alpha: f64, space: Id) -> [f64; 4] {
    if space_of(space) == Space::Gray {
        [red, red, red, alpha]
    } else {
        [red, green, blue, alpha]
    }
}

extern "C" fn color_with_color(class: Class, _: Sel, color: Id) -> Id {
    color_rgba(color).map_or(0, |rgba| color_object(class, rgba))
}

extern "C" fn color_with_red(class: Class, _: Sel, red: f64, green: f64, blue: f64) -> Id {
    color_object(class, [red, green, blue, 1.0])
}

extern "C" fn color_with_red_alpha(class: Class, _: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    color_object(class, [red, green, blue, alpha])
}

extern "C" fn color_with_red_space(class: Class, _: Sel, red: f64, green: f64, blue: f64, space: Id) -> Id {
    color_object(class, in_space(red, green, blue, 1.0, space))
}

extern "C" fn color_with_red_alpha_space(
    class: Class,
    _: Sel,
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
    space: Id,
) -> Id {
    color_object(class, in_space(red, green, blue, alpha, space))
}

/// Reads "r g b a"; a missing alpha is 1.
extern "C" fn color_with_string(class: Class, _: Sel, text: Id) -> Id {
    let values = numbers_in(&string::get(text));
    let part = |index: usize, otherwise: f64| values.get(index).copied().unwrap_or(otherwise);
    color_object(class, [part(0, 0.0), part(1, 0.0), part(2, 0.0), part(3, 1.0)])
}

macro_rules! named_color {
    ($name:ident, $rgba:expr) => {
        extern "C" fn $name(class: Class, _: Sel) -> Id {
            color_object(class, $rgba)
        }
    };
}

named_color!(black, [0.0, 0.0, 0.0, 1.0]);
named_color!(white, [1.0, 1.0, 1.0, 1.0]);
named_color!(gray, [0.5, 0.5, 0.5, 1.0]);
named_color!(red, [1.0, 0.0, 0.0, 1.0]);
named_color!(green, [0.0, 1.0, 0.0, 1.0]);
named_color!(blue, [0.0, 0.0, 1.0, 1.0]);
named_color!(cyan, [0.0, 1.0, 1.0, 1.0]);
named_color!(magenta, [1.0, 0.0, 1.0, 1.0]);
named_color!(yellow, [1.0, 1.0, 0.0, 1.0]);
named_color!(clear, [0.0, 0.0, 0.0, 0.0]);

extern "C" fn init_with_color(this: Id, _: Sel, color: Id) -> Id {
    match color_rgba(color) {
        Some(rgba) => set_color(this, rgba),
        None => 0,
    }
}

extern "C" fn init_with_red(this: Id, _: Sel, red: f64, green: f64, blue: f64) -> Id {
    set_color(this, [red, green, blue, 1.0])
}

extern "C" fn init_with_red_alpha(this: Id, _: Sel, red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    set_color(this, [red, green, blue, alpha])
}

extern "C" fn init_with_red_space(this: Id, _: Sel, red: f64, green: f64, blue: f64, space: Id) -> Id {
    set_color(this, in_space(red, green, blue, 1.0, space))
}

extern "C" fn init_with_red_alpha_space(
    this: Id,
    _: Sel,
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
    space: Id,
) -> Id {
    set_color(this, in_space(red, green, blue, alpha, space))
}

fn component(this: Id, index: usize) -> f64 {
    rgba_of(this).map_or(0.0, |rgba| rgba[index])
}

extern "C" fn component_red(this: Id, _: Sel) -> f64 {
    component(this, 0)
}

extern "C" fn component_green(this: Id, _: Sel) -> f64 {
    component(this, 1)
}

extern "C" fn component_blue(this: Id, _: Sel) -> f64 {
    component(this, 2)
}

extern "C" fn component_alpha(this: Id, _: Sel) -> f64 {
    component(this, 3)
}

extern "C" fn component_count(_this: Id, _: Sel) -> usize {
    4
}

/// The pointer stays good as long as the color does.
extern "C" fn components(this: Id, _: Sel) -> *const f64 {
    match payload(this) {
        Some(Payload::Color(rgba)) => rgba.as_ptr(),
        _ => std::ptr::null(),
    }
}

extern "C" fn color_space(_this: Id, _: Sel) -> Id {
    crate::apple::graphics::drawing::space_create_rgb()
}

extern "C" fn color_text(this: Id, _: Sel) -> Id {
    let [red, green, blue, alpha] = rgba_of(this).unwrap_or_default();
    string::hand_out(&format!(
        "{} {} {} {}",
        format_short(red),
        format_short(green),
        format_short(blue),
        format_short(alpha)
    ))
}

extern "C" fn color_description(this: Id, _: Sel) -> Id {
    let [red, green, blue, alpha] = rgba_of(this).unwrap_or_default();
    string::hand_out(&format!(
        "<CIColor {this:#x} ({} {} {} {}) sRGB>",
        format_short(red),
        format_short(green),
        format_short(blue),
        format_short(alpha)
    ))
}

extern "C" fn color_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || rgba_of(other).is_some_and(|rgba| Some(rgba) == rgba_of(this))
}

extern "C" fn color_hash(this: Id, _: Sel) -> usize {
    hash_of(&rgba_of(this).unwrap_or_default())
}

extern "C" fn ui_color_as_color(this: Id, _: Sel) -> Id {
    color_rgba(this).map_or(0, new_color)
}

extern "C" fn ui_color_with_color(_class: Class, _: Sel, color: Id) -> Id {
    rgba_of(color).map_or(0, make_color)
}

extern "C" fn ui_color_init_with_color(_this: Id, _: Sel, color: Id) -> Id {
    rgba_of(color).map_or(0, make_color)
}

fn vector_object(class: Class, values: Vec<f64>) -> Id {
    counted::autorelease(make(class, Payload::Vector(Arc::new(values))))
}

fn set_vector(this: Id, values: Vec<f64>) -> Id {
    adopt(this, Payload::Vector(Arc::new(values)))
}

fn read_values(values: *const f64, count: usize) -> Vec<f64> {
    if values.is_null() || count == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(values, count) }.to_vec()
}

fn rect_values(rect: Rect) -> Vec<f64> {
    vec![rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
}

fn transform_values(transform: Transform) -> Vec<f64> {
    vec![
        transform.a,
        transform.b,
        transform.c,
        transform.d,
        transform.tx,
        transform.ty,
    ]
}

extern "C" fn vector_with_x(class: Class, _: Sel, x: f64) -> Id {
    vector_object(class, vec![x])
}

extern "C" fn vector_with_two(class: Class, _: Sel, x: f64, y: f64) -> Id {
    vector_object(class, vec![x, y])
}

extern "C" fn vector_with_three(class: Class, _: Sel, x: f64, y: f64, z: f64) -> Id {
    vector_object(class, vec![x, y, z])
}

extern "C" fn vector_with_four(class: Class, _: Sel, x: f64, y: f64, z: f64, w: f64) -> Id {
    vector_object(class, vec![x, y, z, w])
}

extern "C" fn vector_with_values(class: Class, _: Sel, values: *const f64, count: usize) -> Id {
    vector_object(class, read_values(values, count))
}

extern "C" fn vector_with_point(class: Class, _: Sel, point: Point) -> Id {
    vector_object(class, vec![point.x, point.y])
}

extern "C" fn vector_with_rect(class: Class, _: Sel, rect: Rect) -> Id {
    vector_object(class, rect_values(rect))
}

extern "C" fn vector_with_transform(class: Class, _: Sel, transform: Transform) -> Id {
    vector_object(class, transform_values(transform))
}

extern "C" fn vector_with_string(class: Class, _: Sel, text: Id) -> Id {
    vector_object(class, numbers_in(&string::get(text)))
}

extern "C" fn vector_init_x(this: Id, _: Sel, x: f64) -> Id {
    set_vector(this, vec![x])
}

extern "C" fn vector_init_two(this: Id, _: Sel, x: f64, y: f64) -> Id {
    set_vector(this, vec![x, y])
}

extern "C" fn vector_init_three(this: Id, _: Sel, x: f64, y: f64, z: f64) -> Id {
    set_vector(this, vec![x, y, z])
}

extern "C" fn vector_init_four(this: Id, _: Sel, x: f64, y: f64, z: f64, w: f64) -> Id {
    set_vector(this, vec![x, y, z, w])
}

extern "C" fn vector_init_values(this: Id, _: Sel, values: *const f64, count: usize) -> Id {
    set_vector(this, read_values(values, count))
}

extern "C" fn vector_init_point(this: Id, _: Sel, point: Point) -> Id {
    set_vector(this, vec![point.x, point.y])
}

extern "C" fn vector_init_rect(this: Id, _: Sel, rect: Rect) -> Id {
    set_vector(this, rect_values(rect))
}

extern "C" fn vector_init_transform(this: Id, _: Sel, transform: Transform) -> Id {
    set_vector(this, transform_values(transform))
}

extern "C" fn vector_init_string(this: Id, _: Sel, text: Id) -> Id {
    set_vector(this, numbers_in(&string::get(text)))
}

/// The value at `index`; 0 past the end, as `CIVector` answers.
fn value_at(this: Id, index: usize) -> f64 {
    values_of(this)
        .and_then(|values| values.get(index).copied())
        .unwrap_or(0.0)
}

extern "C" fn vector_x(this: Id, _: Sel) -> f64 {
    value_at(this, 0)
}

extern "C" fn vector_y(this: Id, _: Sel) -> f64 {
    value_at(this, 1)
}

extern "C" fn vector_z(this: Id, _: Sel) -> f64 {
    value_at(this, 2)
}

extern "C" fn vector_w(this: Id, _: Sel) -> f64 {
    value_at(this, 3)
}

extern "C" fn vector_count(this: Id, _: Sel) -> usize {
    values_of(this).map_or(0, |values| values.len())
}

extern "C" fn vector_value_at(this: Id, _: Sel, index: usize) -> f64 {
    value_at(this, index)
}

extern "C" fn vector_point(this: Id, _: Sel) -> Point {
    Point {
        x: value_at(this, 0),
        y: value_at(this, 1),
    }
}

extern "C" fn vector_rect(this: Id, _: Sel) -> Rect {
    Rect {
        origin: vector_point(this, 0),
        size: Size {
            width: value_at(this, 2),
            height: value_at(this, 3),
        },
    }
}

extern "C" fn vector_transform(this: Id, _: Sel) -> Transform {
    Transform {
        a: value_at(this, 0),
        b: value_at(this, 1),
        c: value_at(this, 2),
        d: value_at(this, 3),
        tx: value_at(this, 4),
        ty: value_at(this, 5),
    }
}

extern "C" fn vector_text(this: Id, _: Sel) -> Id {
    let parts: Vec<String> = values_of(this)
        .map(|values| values.iter().map(|&number| format_short(number)).collect())
        .unwrap_or_default();
    string::hand_out(&format!("[{}]", parts.join(" ")))
}

/// Formats `number` like C's `%g` (six significant digits, trimming trailing fractional zeros).
fn format_short(number: f64) -> String {
    if !number.is_finite() {
        return number.to_string();
    }
    if number == 0.0 {
        return "0".to_string();
    }
    let magnitude = number.abs();
    let exponent = magnitude.log10().floor() as i32;
    if (-4..6).contains(&exponent) {
        let decimals = (5 - exponent).max(0) as usize;
        let text = format!("{number:.decimals$}");
        trim_trailing_zeros(text)
    } else {
        let scientific = format!("{number:.5e}");
        let Some((mantissa, power)) = scientific.split_once('e') else {
            return scientific;
        };
        let clean_mantissa = trim_trailing_zeros(mantissa.to_string());
        let exp_value: i32 = power.parse().unwrap_or(0);
        if exp_value >= 0 {
            format!("{clean_mantissa}e+{exp_value:02}")
        } else {
            format!("{clean_mantissa}e-{:02}", -exp_value)
        }
    }
}

fn trim_trailing_zeros(mut text: String) -> String {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        return "0".to_string();
    }
    text
}

extern "C" fn vector_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || values_of(other).is_some_and(|values| Some(values) == values_of(this))
}

extern "C" fn vector_hash(this: Id, _: Sel) -> usize {
    hash_of(&values_of(this).map_or_else(Vec::new, |values| values.to_vec()))
}

fn hash_of(values: &[f64]) -> usize {
    values.iter().fold(values.len(), |hash, value| {
        hash.rotate_left(7) ^ value.to_bits() as usize
    })
}

/// The numbers in a text such as "[1 2 3]" or "1 0 0 1".
fn numbers_in(text: &str) -> Vec<f64> {
    text.split(|character: char| character.is_whitespace() || matches!(character, '[' | ']' | ','))
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or(0.0))
        .collect()
}

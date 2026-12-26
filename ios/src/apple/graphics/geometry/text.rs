//! UIKit text formatting and parsing for `CGPoint`, `CGSize`, and `CGRect`.
//!
//! Handles Apple's `"{x, y}"`, `"{w, h}"`, and `"{{x, y}, {w, h}}"` string representations. Used by
//! `super::register` and `crate::apple::core_data::collections::value` (via `super::numbers`). Uses
//! `super::{Point, Rect, Size}`, `crate::apple::core_data::string`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: digit counts, `numbers` parser, `register`, number
//! formatting helper, and `CG*FromString` / `NSStringFromCG*` C exports.

use super::{Point, Rect, Size, Transform};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Significant digits that show a `double` and a whole-number `float` completely.
const DOUBLE_DIGITS: i32 = 17;
const FLOAT_DIGITS: i32 = 8;

/// Edge insets `{ top, left, bottom, right }` matching UIKit's `UIEdgeInsets` C layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct EdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

/// Parses up to `COUNT` numbers in order from `text` (missing entries default to `0.0`, as UIKit gives).
pub(crate) fn numbers<const COUNT: usize>(text: &str) -> [f64; COUNT] {
    let mut output = [0.0; COUNT];
    let parsed = text
        .split(|character: char| !(character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'e' | 'E')))
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<f64>().unwrap_or(0.0));
    for (slot, value) in output.iter_mut().zip(parsed) {
        *slot = value;
    }
    output
}

/// Registers `CG{Point,Size,Rect,AffineTransform}FromString`, `UIEdgeInsetsFromString`, and `NSStringFrom*`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGPointFromString", point_from_string as usize);
    registry.function("CGSizeFromString", size_from_string as usize);
    registry.function("CGRectFromString", rect_from_string as usize);
    registry.function("CGAffineTransformFromString", affine_transform_from_string as usize);
    registry.function("UIEdgeInsetsFromString", edge_insets_from_string as usize);
    registry.function("NSStringFromCGPoint", string_from_point as usize);
    registry.function("NSStringFromCGSize", string_from_size as usize);
    registry.function("NSStringFromCGRect", string_from_rect as usize);
    registry.function("NSStringFromCGAffineTransform", string_from_affine_transform as usize);
    registry.function("NSStringFromUIEdgeInsets", string_from_edge_insets as usize);
}

/// Writes a coordinate with all of its digits, as UIKit does.
///
/// A 32-bit game's coordinates are floats, which have fewer digits; a value that is exactly a
/// float and has a fraction is shown as one.
pub(super) fn number_text(value: f64) -> String {
    let digits = if value.fract() != 0.0 && (value as f32) as f64 == value {
        FLOAT_DIGITS
    } else {
        DOUBLE_DIGITS
    };
    collections::general_text(value, digits)
}

/// `{x, y}`, also used for a size's width and height.
pub(crate) fn pair_text(first: f64, second: f64) -> String {
    format!("{{{}, {}}}", number_text(first), number_text(second))
}

/// `{{x, y}, {width, height}}`.
pub(crate) fn rect_text(rect: Rect) -> String {
    format!(
        "{{{}, {}}}",
        pair_text(rect.origin.x, rect.origin.y),
        pair_text(rect.size.width, rect.size.height)
    )
}

extern "C" fn point_from_string(text: Id) -> Point {
    let [x, y] = numbers(&string::get(text));
    Point { x, y }
}

extern "C" fn size_from_string(text: Id) -> Size {
    let [width, height] = numbers(&string::get(text));
    Size { width, height }
}

extern "C" fn rect_from_string(text: Id) -> Rect {
    let [x, y, width, height] = numbers(&string::get(text));
    Rect::new(x, y, width, height)
}

extern "C" fn string_from_point(point: Point) -> Id {
    string::make(&pair_text(point.x, point.y))
}

extern "C" fn string_from_size(size: Size) -> Id {
    string::make(&pair_text(size.width, size.height))
}

extern "C" fn string_from_rect(rect: Rect) -> Id {
    string::make(&rect_text(rect))
}

extern "C" fn affine_transform_from_string(text: Id) -> Transform {
    let [a, b, c, d, tx, ty] = numbers(&string::get(text));
    Transform { a, b, c, d, tx, ty }
}

extern "C" fn string_from_affine_transform(transform: Transform) -> Id {
    string::make(&format!(
        "[{}, {}, {}, {}, {}, {}]",
        number_text(transform.a),
        number_text(transform.b),
        number_text(transform.c),
        number_text(transform.d),
        number_text(transform.tx),
        number_text(transform.ty)
    ))
}

extern "C" fn edge_insets_from_string(text: Id) -> EdgeInsets {
    let [top, left, bottom, right] = numbers(&string::get(text));
    EdgeInsets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn string_from_edge_insets(insets: EdgeInsets) -> Id {
    string::make(&format!(
        "{{{}, {}, {}, {}}}",
        number_text(insets.top),
        number_text(insets.left),
        number_text(insets.bottom),
        number_text(insets.right)
    ))
}

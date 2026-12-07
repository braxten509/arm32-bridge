//! UIKit text formatting and parsing for `CGPoint`, `CGSize`, and `CGRect`.
//!
//! Handles Apple's `"{x, y}"`, `"{w, h}"`, and `"{{x, y}, {w, h}}"` string representations. Used by
//! `super::register` and `crate::apple::core_data::collections::value` (via `super::numbers`). Uses
//! `super::{Point, Rect, Size}`, `crate::apple::core_data::string`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: integer-format threshold constant, `numbers` parser, `register`, number
//! formatting helper, and `CG*FromString` / `NSStringFromCG*` C exports.

use super::{Point, Rect, Size, Transform};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const WHOLE_NUMBER_LIMIT: f64 = 1e15;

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

/// Formats a floating-point number as UIKit writes it (`%g`, without trailing zeros).
fn number_text(value: f64) -> String {
    if value == value.trunc() && value.abs() < WHOLE_NUMBER_LIMIT {
        format!("{}", value as i64)
    } else {
        let text = format!("{value:.6}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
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
    string::make(&format!("{{{}, {}}}", number_text(point.x), number_text(point.y)))
}

extern "C" fn string_from_size(size: Size) -> Id {
    string::make(&format!(
        "{{{}, {}}}",
        number_text(size.width),
        number_text(size.height)
    ))
}

extern "C" fn string_from_rect(rect: Rect) -> Id {
    string::make(&format!(
        "{{{{{}, {}}}, {{{}, {}}}}}",
        number_text(rect.origin.x),
        number_text(rect.origin.y),
        number_text(rect.size.width),
        number_text(rect.size.height)
    ))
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

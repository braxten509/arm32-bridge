//! UIKit text formatting and parsing for `CGPoint`, `CGSize`, and `CGRect`.
//!
//! Handles Apple's `"{x, y}"`, `"{w, h}"`, and `"{{x, y}, {w, h}}"` string representations. Used by
//! `super::register` and `crate::apple::core_data::collections::value` (via `super::numbers`). Uses
//! `super::{Point, Rect, Size}`, `crate::apple::core_data::string`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: integer-format threshold constant, `numbers` parser, `register`, number
//! formatting helper, and `CG*FromString` / `NSStringFromCG*` C exports.

use super::{Point, Rect, Size};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const WHOLE_NUMBER_LIMIT: f64 = 1e15;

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

/// Registers `CG{Point,Size,Rect}FromString` and `NSStringFromCG{Point,Size,Rect}`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGPointFromString", point_from_string as usize);
    registry.function("CGSizeFromString", size_from_string as usize);
    registry.function("CGRectFromString", rect_from_string as usize);
    registry.function("NSStringFromCGPoint", string_from_point as usize);
    registry.function("NSStringFromCGSize", string_from_size as usize);
    registry.function("NSStringFromCGRect", string_from_rect as usize);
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

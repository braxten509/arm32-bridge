//! Core Graphics `CGRect` operations, `CGRectNull`, and `CGPoint` dictionary decoding.
//!
//! Used by `super::register` to expose `CGRect*` and `CGPointMakeWithDictionaryRepresentation` C
//! symbols, and by `super::affine` for `is_null`. Uses `super::{Point, Rect, Size}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `NULL_RECT` constant, `register`, shared `is_null` helper, Core Graphics
//! C exports, private `is_infinite` helper, and `CGRectInset` unit tests.

use super::{Point, Rect, Size};
use crate::apple::core_data::collections::{dictionary_get, is_dictionary, is_number, number_as_f64};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const NULL_RECT: Rect = Rect {
    origin: Point {
        x: f64::INFINITY,
        y: f64::INFINITY,
    },
    size: Size {
        width: 0.0,
        height: 0.0,
    },
};

/// Registers `CGRect*`, `CGRectNull`, and `CGPointMakeWithDictionaryRepresentation`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGRectIntersectsRect", rect_intersects_rect as usize);
    registry.function(
        "CGPointMakeWithDictionaryRepresentation",
        point_make_with_dictionary as usize,
    );
    registry.function("CGRectGetWidth", rect_get_width as usize);
    registry.function("CGRectGetHeight", rect_get_height as usize);
    registry.function("CGRectGetMinX", rect_get_min_x as usize);
    registry.function("CGRectGetMinY", rect_get_min_y as usize);
    registry.function("CGRectGetMaxX", rect_get_max_x as usize);
    registry.function("CGRectGetMaxY", rect_get_max_y as usize);
    registry.function("CGRectGetMidX", rect_get_mid_x as usize);
    registry.function("CGRectGetMidY", rect_get_mid_y as usize);
    registry.function("CGRectContainsPoint", rect_contains_point as usize);
    registry.function("CGRectInset", rect_inset as usize);
    registry.function("CGRectOffset", rect_offset as usize);
    registry.function("CGRectEqualToRect", rect_equal as usize);
    registry.function("CGRectIsEmpty", rect_is_empty as usize);
    registry.function("CGRectMake", rect_make as usize);
    registry.function("CGRectUnion", rect_union as usize);
    registry.function("CGRectIsNull", rect_is_null as usize);
    registry.data("CGRectNull", leak(NULL_RECT));
}

/// Reports whether `rect` represents `CGRectNull`.
pub(super) fn is_null(rect: Rect) -> bool {
    rect.origin.x.is_infinite() || rect.origin.y.is_infinite()
}

/// Reports whether `rect` is `CGRectInfinite` (using `FLT_MAX` in 32-bit games or `DBL_MAX` in 64-bit).
fn is_infinite(rect: Rect) -> bool {
    let matches_limit = |limit: f64| {
        rect.origin.x == -limit / 2.0
            && rect.origin.y == -limit / 2.0
            && rect.size.width == limit
            && rect.size.height == limit
    };
    matches_limit(f64::MAX) || matches_limit(f32::MAX as f64)
}

extern "C" fn rect_get_width(rect: Rect) -> f64 {
    rect.standard().size.width
}

extern "C" fn rect_get_height(rect: Rect) -> f64 {
    rect.standard().size.height
}

extern "C" fn rect_get_min_x(rect: Rect) -> f64 {
    rect.standard().origin.x
}

extern "C" fn rect_get_min_y(rect: Rect) -> f64 {
    rect.standard().origin.y
}

extern "C" fn rect_get_max_x(rect: Rect) -> f64 {
    let standard = rect.standard();
    standard.origin.x + standard.size.width
}

extern "C" fn rect_get_max_y(rect: Rect) -> f64 {
    let standard = rect.standard();
    standard.origin.y + standard.size.height
}

extern "C" fn rect_get_mid_x(rect: Rect) -> f64 {
    let standard = rect.standard();
    standard.origin.x + standard.size.width / 2.0
}

extern "C" fn rect_get_mid_y(rect: Rect) -> f64 {
    let standard = rect.standard();
    standard.origin.y + standard.size.height / 2.0
}

extern "C" fn rect_contains_point(rect: Rect, point: Point) -> bool {
    let standard = rect.standard();
    point.x >= standard.origin.x
        && point.x < standard.origin.x + standard.size.width
        && point.y >= standard.origin.y
        && point.y < standard.origin.y + standard.size.height
}

/// As CoreGraphics' (0x1942a): null and infinite rects come back as they
/// are; a side that would go below zero gives `CGRectNull`.
extern "C" fn rect_inset(rect: Rect, delta_x: f64, delta_y: f64) -> Rect {
    if is_null(rect) || is_infinite(rect) {
        return rect;
    }
    let standard = rect.standard();
    let (width, height) = (
        standard.size.width - 2.0 * delta_x,
        standard.size.height - 2.0 * delta_y,
    );
    if width < 0.0 || height < 0.0 {
        return NULL_RECT;
    }
    Rect::new(standard.origin.x + delta_x, standard.origin.y + delta_y, width, height)
}

extern "C" fn rect_offset(rect: Rect, delta_x: f64, delta_y: f64) -> Rect {
    Rect::new(
        rect.origin.x + delta_x,
        rect.origin.y + delta_y,
        rect.size.width,
        rect.size.height,
    )
}

extern "C" fn rect_equal(first: Rect, second: Rect) -> bool {
    first.standard() == second.standard()
}

extern "C" fn rect_is_empty(rect: Rect) -> bool {
    rect.size.width == 0.0 || rect.size.height == 0.0
}

extern "C" fn rect_make(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}

extern "C" fn rect_is_null(rect: Rect) -> bool {
    is_null(rect)
}

/// The smallest rectangle holding both (a null rectangle adds nothing; empty ones still count).
extern "C" fn rect_union(first: Rect, second: Rect) -> Rect {
    if is_null(first) {
        return second.standard();
    }
    if is_null(second) {
        return first.standard();
    }
    let (left, right) = (first.standard(), second.standard());
    let (min_x, min_y) = (left.origin.x.min(right.origin.x), left.origin.y.min(right.origin.y));
    let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Whether the rectangles share any area (touching edges don't; a null one never does).
extern "C" fn rect_intersects_rect(first: Rect, second: Rect) -> bool {
    if is_null(first) || is_null(second) {
        return false;
    }
    let (left, right) = (first.standard(), second.standard());
    left.origin.x < right.origin.x + right.size.width
        && right.origin.x < left.origin.x + left.size.width
        && left.origin.y < right.origin.y + right.size.height
        && right.origin.y < left.origin.y + left.size.height
}

/// `CGPointMakeWithDictionaryRepresentation`: reads numbers under `"X"` and `"Y"`
/// (`CGPointCreateDictionaryRepresentation`'s form); returns `false` when one is missing.
extern "C" fn point_make_with_dictionary(dictionary: Id, point: *mut Point) -> bool {
    if !is_dictionary(dictionary) || point.is_null() {
        return false;
    }
    let value = |key: &str| {
        Some(dictionary_get(dictionary, string::make(key)))
            .filter(|&entry| is_number(entry))
            .map(number_as_f64)
    };
    let (Some(x), Some(y)) = (value("X"), value("Y")) else {
        return false;
    };
    unsafe { *point = Point { x, y } };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CoreGraphics' `CGRectInset` (0x1942a): returns `CGRectNull` when the result would
    /// have a negative side; null and infinite rects come back unchanged.
    #[test]
    fn insetting_too_far_gives_the_null_rect() {
        assert_eq!(
            rect_inset(Rect::new(0.0, 0.0, 10.0, 10.0), 2.0, 3.0),
            Rect::new(2.0, 3.0, 6.0, 4.0)
        );
        assert!(
            is_null(rect_inset(Rect::new(0.0, 0.0, 10.0, 10.0), 6.0, 0.0)),
            "too wide an inset"
        );
        assert!(is_null(rect_inset(NULL_RECT, 1.0, 1.0)));
        let infinite = Rect::new(-f64::MAX / 2.0, -f64::MAX / 2.0, f64::MAX, f64::MAX);
        assert_eq!(rect_inset(infinite, 5.0, 5.0), infinite);
        // A 32-bit game's CGRectInfinite is built from FLT_MAX.
        let infinite32 = Rect::new(
            -f32::MAX as f64 / 2.0,
            -f32::MAX as f64 / 2.0,
            f32::MAX as f64,
            f32::MAX as f64,
        );
        assert_eq!(rect_inset(infinite32, 1e37, 1e37), infinite32);
    }
}

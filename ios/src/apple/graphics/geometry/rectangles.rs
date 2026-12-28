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
use crate::apple::core_data::collections::{
    dictionary_from, dictionary_named, is_dictionary, is_number, number_as_f64, number_float,
};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const RECT_EDGE_MIN_X: u32 = 0;
const RECT_EDGE_MIN_Y: u32 = 1;
const RECT_EDGE_MAX_X: u32 = 2;
const RECT_EDGE_MAX_Y: u32 = 3;

/// Core Graphics sentinel for a non-existent rectangle (`CGRectNull`).
pub(crate) const NULL_RECT: Rect = Rect {
    origin: Point {
        x: f64::INFINITY,
        y: f64::INFINITY,
    },
    size: Size {
        width: 0.0,
        height: 0.0,
    },
};

/// Core Graphics sentinel covering the entire plane (`CGRectInfinite`).
pub(crate) const INFINITE_RECT: Rect = Rect {
    origin: Point {
        x: -f64::MAX / 2.0,
        y: -f64::MAX / 2.0,
    },
    size: Size {
        width: f64::MAX,
        height: f64::MAX,
    },
};

/// Registers `CGRect*`, `CGRectNull`, and `CGPointMakeWithDictionaryRepresentation`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGRectIntersectsRect", rect_intersects_rect as usize);
    registry.function("CGRectContainsRect", rect_contains_rect as usize);
    registry.function("CGRectDivide", rect_divide as usize);
    registry.function("CGRectIntegral", rect_integral as usize);
    registry.function("CGRectIntersection", rect_intersection as usize);
    registry.function("CGRectIsInfinite", rect_is_infinite as usize);
    registry.function("CGRectStandardize", rect_standardize as usize);
    registry.function("CGPointEqualToPoint", point_equal as usize);
    registry.function("CGSizeEqualToSize", size_equal as usize);
    registry.function(
        "CGPointCreateDictionaryRepresentation",
        point_create_dictionary as usize,
    );
    registry.function(
        "CGPointMakeWithDictionaryRepresentation",
        point_make_with_dictionary as usize,
    );
    registry.function("CGSizeCreateDictionaryRepresentation", size_create_dictionary as usize);
    registry.function(
        "CGSizeMakeWithDictionaryRepresentation",
        size_make_with_dictionary as usize,
    );
    registry.function("CGRectCreateDictionaryRepresentation", rect_create_dictionary as usize);
    registry.function(
        "CGRectMakeWithDictionaryRepresentation",
        rect_make_with_dictionary as usize,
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
    registry.data("CGRectInfinite", leak(INFINITE_RECT));
}

/// Reports whether `rect` represents `CGRectNull`.
pub(crate) fn is_null(rect: Rect) -> bool {
    rect.origin.x.is_infinite() || rect.origin.y.is_infinite()
}

/// Reports whether `rect` is `CGRectInfinite` (using `FLT_MAX` in 32-bit games or `DBL_MAX` in 64-bit).
pub(crate) fn is_infinite(rect: Rect) -> bool {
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
    is_null(rect) || rect.size.width == 0.0 || rect.size.height == 0.0
}

extern "C" fn rect_is_infinite(rect: Rect) -> bool {
    is_infinite(rect)
}

extern "C" fn rect_standardize(rect: Rect) -> Rect {
    if is_null(rect) || is_infinite(rect) {
        return rect;
    }
    rect.standard()
}

extern "C" fn rect_integral(rect: Rect) -> Rect {
    if is_null(rect) || is_infinite(rect) {
        return rect;
    }
    let standard = rect.standard();
    let min_x = standard.origin.x.floor();
    let min_y = standard.origin.y.floor();
    let max_x = (standard.origin.x + standard.size.width).ceil();
    let max_y = (standard.origin.y + standard.size.height).ceil();
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn rect_intersection(first: Rect, second: Rect) -> Rect {
    if is_null(first) || is_null(second) {
        return NULL_RECT;
    }
    if is_infinite(first) {
        return second.standard();
    }
    if is_infinite(second) {
        return first.standard();
    }
    let (left, right) = (first.standard(), second.standard());
    let min_x = left.origin.x.max(right.origin.x);
    let min_y = left.origin.y.max(right.origin.y);
    let max_x = (left.origin.x + left.size.width).min(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).min(right.origin.y + right.size.height);
    if max_x < min_x || max_y < min_y {
        return NULL_RECT;
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn rect_contains_rect(outer: Rect, inner: Rect) -> bool {
    if is_null(outer) || is_null(inner) {
        return false;
    }
    if is_infinite(outer) {
        return true;
    }
    if is_infinite(inner) {
        return false;
    }
    let (first, second) = (outer.standard(), inner.standard());
    second.origin.x >= first.origin.x
        && second.origin.y >= first.origin.y
        && second.origin.x + second.size.width <= first.origin.x + first.size.width
        && second.origin.y + second.size.height <= first.origin.y + first.size.height
}

extern "C" fn rect_divide(rect: Rect, slice_out: *mut Rect, remainder_out: *mut Rect, amount: f64, edge: u32) {
    if is_null(rect) {
        if !slice_out.is_null() {
            unsafe { *slice_out = NULL_RECT };
        }
        if !remainder_out.is_null() {
            unsafe { *remainder_out = NULL_RECT };
        }
        return;
    }
    let standard = rect.standard();
    let clamped = amount.max(0.0);
    let (slice, remainder) = match edge {
        RECT_EDGE_MIN_X => {
            let cut = clamped.min(standard.size.width);
            (
                Rect::new(standard.origin.x, standard.origin.y, cut, standard.size.height),
                Rect::new(
                    standard.origin.x + cut,
                    standard.origin.y,
                    standard.size.width - cut,
                    standard.size.height,
                ),
            )
        }
        RECT_EDGE_MIN_Y => {
            let cut = clamped.min(standard.size.height);
            (
                Rect::new(standard.origin.x, standard.origin.y, standard.size.width, cut),
                Rect::new(
                    standard.origin.x,
                    standard.origin.y + cut,
                    standard.size.width,
                    standard.size.height - cut,
                ),
            )
        }
        RECT_EDGE_MAX_X => {
            let cut = clamped.min(standard.size.width);
            let split = standard.size.width - cut;
            (
                Rect::new(standard.origin.x + split, standard.origin.y, cut, standard.size.height),
                Rect::new(standard.origin.x, standard.origin.y, split, standard.size.height),
            )
        }
        RECT_EDGE_MAX_Y => {
            let cut = clamped.min(standard.size.height);
            let split = standard.size.height - cut;
            (
                Rect::new(standard.origin.x, standard.origin.y + split, standard.size.width, cut),
                Rect::new(standard.origin.x, standard.origin.y, standard.size.width, split),
            )
        }
        _ => (Rect::default(), standard),
    };
    if !slice_out.is_null() {
        unsafe { *slice_out = slice };
    }
    if !remainder_out.is_null() {
        unsafe { *remainder_out = remainder };
    }
}

extern "C" fn point_equal(first: Point, second: Point) -> bool {
    first == second
}

extern "C" fn size_equal(first: Size, second: Size) -> bool {
    first == second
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

fn dictionary_number(dictionary: Id, key: &str) -> Option<f64> {
    Some(dictionary_named(dictionary, key))
        .filter(|&entry| is_number(entry))
        .map(number_as_f64)
}

extern "C" fn point_create_dictionary(point: Point) -> Id {
    let dictionary = dictionary_from(&[
        (string::hand_out("X"), number_float(point.x)),
        (string::hand_out("Y"), number_float(point.y)),
    ]);
    counted::retain(dictionary)
}

/// `CGPointMakeWithDictionaryRepresentation`: reads numbers under `"X"` and `"Y"`
/// (`CGPointCreateDictionaryRepresentation`'s form); returns `false` when one is missing.
extern "C" fn point_make_with_dictionary(dictionary: Id, point: *mut Point) -> bool {
    if !is_dictionary(dictionary) || point.is_null() {
        return false;
    }
    let (Some(x), Some(y)) = (dictionary_number(dictionary, "X"), dictionary_number(dictionary, "Y")) else {
        return false;
    };
    unsafe { *point = Point { x, y } };
    true
}

extern "C" fn size_create_dictionary(size: Size) -> Id {
    let dictionary = dictionary_from(&[
        (string::hand_out("Width"), number_float(size.width)),
        (string::hand_out("Height"), number_float(size.height)),
    ]);
    counted::retain(dictionary)
}

extern "C" fn size_make_with_dictionary(dictionary: Id, size: *mut Size) -> bool {
    if !is_dictionary(dictionary) || size.is_null() {
        return false;
    }
    let (Some(width), Some(height)) = (
        dictionary_number(dictionary, "Width"),
        dictionary_number(dictionary, "Height"),
    ) else {
        return false;
    };
    unsafe { *size = Size { width, height } };
    true
}

extern "C" fn rect_create_dictionary(rect: Rect) -> Id {
    let dictionary = dictionary_from(&[
        (string::hand_out("X"), number_float(rect.origin.x)),
        (string::hand_out("Y"), number_float(rect.origin.y)),
        (string::hand_out("Width"), number_float(rect.size.width)),
        (string::hand_out("Height"), number_float(rect.size.height)),
    ]);
    counted::retain(dictionary)
}

extern "C" fn rect_make_with_dictionary(dictionary: Id, rect: *mut Rect) -> bool {
    if !is_dictionary(dictionary) || rect.is_null() {
        return false;
    }
    let (Some(x), Some(y), Some(width), Some(height)) = (
        dictionary_number(dictionary, "X"),
        dictionary_number(dictionary, "Y"),
        dictionary_number(dictionary, "Width"),
        dictionary_number(dictionary, "Height"),
    ) else {
        return false;
    };
    unsafe { *rect = Rect::new(x, y, width, height) };
    true
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// CoreGraphics' `CGRectInset` (0x1942a): returns `CGRectNull` when the result would
    /// have a negative side; null and infinite rects come back unchanged.
    #[own_test]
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

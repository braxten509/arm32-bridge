//! `UIPageControl`, and the pieces that page controls and pickers draw.
//!
//! Used by `apple::register` to define the class and by `graphics::pictures` (via `pieces`)
//! to draw page dots and picker rows. Uses sibling `controls`, `touch`, and `views`, along with
//! `graphics::{drawing, geometry}`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: shared constants, `Piece`, public `pieces` and `register` entry points,
//! `UIPageControl` methods, and tests.

use std::sync::OnceLock;

use super::controls;
use super::touch;
use super::views::view_state;
use crate::apple::graphics::drawing::{color_rgba, TextLook};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIControlEventValueChanged`.
const VALUE_CHANGED: usize = 1 << 12;
const DOT_DIAMETER: f64 = 7.0;
/// Distance from one page dot's left edge to the next dot's left edge.
const DOT_PITCH: f64 = 16.0;
const PAGE_CONTROL_HEIGHT: f64 = 36.0;
const DEFAULT_DOT_COLOR: [f64; 4] = [1.0, 1.0, 1.0, 0.3];
const DEFAULT_CURRENT_DOT_COLOR: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

const CONTROL_INSTANCE_SIZE: usize = 16;

static PAGE_CONTROL_CLASS: OnceLock<Class> = OnceLock::new();
static PICKER_VIEW_CLASS: OnceLock<Class> = OnceLock::new();

/// Something a control without parts of its own shows, in its own points.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Color([f64; 4], Rect),
    /// A round dot filling the rectangle.
    Dot([f64; 4], Rect),
    Text(TextLook, Rect),
    /// A `UIImage` over the rectangle, stretched as its caps say.
    Picture(Id, Rect),
}

/// Returns the visual pieces a page control or picker draws, or `None` for other views.
pub fn pieces(view: Id) -> Option<Vec<Piece>> {
    let page_class = picker_class(&PAGE_CONTROL_CLASS, "UIPageControl");
    if page_class != 0 && runtime::is_kind_of(view, page_class) {
        return Some(page_pieces(view));
    }
    let picker_class_id = picker_class(&PICKER_VIEW_CLASS, "UIPickerView");
    if picker_class_id != 0 && runtime::is_kind_of(view, picker_class_id) {
        return Some(controls::picker_pieces(view));
    }
    None
}

/// Registers the `UIPageControl` class and its methods.
pub fn register() {
    let page_control = define_class("UIPageControl", "UIControl", CONTROL_INSTANCE_SIZE);
    methods(
        page_control,
        &[
            ("numberOfPages", pages as usize),
            ("setNumberOfPages:", set_pages as usize),
            ("currentPage", current_page as usize),
            ("setCurrentPage:", set_current_page as usize),
            ("hidesForSinglePage", hides_single as usize),
            ("setHidesForSinglePage:", set_hides_single as usize),
            ("defersCurrentPageDisplay", defers as usize),
            ("setDefersCurrentPageDisplay:", set_defers as usize),
            ("updateCurrentPageDisplay", update_display as usize),
            ("pageIndicatorTintColor", dot_color as usize),
            ("setPageIndicatorTintColor:", set_dot_color as usize),
            ("currentPageIndicatorTintColor", current_dot_color as usize),
            ("setCurrentPageIndicatorTintColor:", set_current_dot_color as usize),
            ("sizeForNumberOfPages:", size_for_pages as usize),
            ("endTrackingWithTouch:withEvent:", page_end_tracking as usize),
        ],
    );
}

fn color_of(color: Id, default: [f64; 4]) -> [f64; 4] {
    color_rgba(color).unwrap_or(default)
}

fn size_of(view: Id) -> Size {
    view_state(view).frame.size
}

/// Looks up a class pointer once it exists, retrying while it is still unregistered (`0`).
fn picker_class(cell: &'static OnceLock<Class>, name: &str) -> Class {
    if let Some(&class) = cell.get() {
        return class;
    }
    let class = runtime::class_named(name);
    if class != 0 {
        let _ = cell.set(class);
    }
    class
}

// ----- UIPageControl -----

define_property!(pages, set_pages_raw, "numberOfPages", isize, 0);
define_property!(current_page, set_current_raw, "currentPage", isize, 0);
define_property!(hides_single, set_hides_single, "hidesForSinglePage", bool, false);
define_property!(defers, set_defers, "defersCurrentPageDisplay", bool, false);
define_property!(dot_color, set_dot_color, "pageIndicatorTintColor", id, 0);
define_property!(
    current_dot_color,
    set_current_dot_color,
    "currentPageIndicatorTintColor",
    id,
    0
);

fn clamp_page(page: isize, page_count: isize) -> isize {
    page.clamp(0, (page_count - 1).max(0))
}

/// Returns the page whose dot shows bright, respecting `defersCurrentPageDisplay`.
fn shown_page(this: Id) -> isize {
    if defers(this, 0) {
        property_get(this, "displayedPage").map_or_else(|| current_page(this, 0), |value| value as isize)
    } else {
        current_page(this, 0)
    }
}

extern "C" fn set_current_page(this: Id, selector: Sel, page: isize) {
    set_current_raw(this, selector, clamp_page(page, pages(this, 0)));
    property_set(this, "displayedPage", current_page(this, 0) as u64);
}

extern "C" fn set_pages(this: Id, selector: Sel, count: isize) {
    set_pages_raw(this, selector, count.max(0));
    set_current_page(this, selector, current_page(this, 0));
    controls::own_size_changed(this);
}

extern "C" fn update_display(this: Id, _: Sel) {
    property_set(this, "displayedPage", current_page(this, 0) as u64);
}

fn dots_width(count: isize) -> f64 {
    if count <= 0 {
        0.0
    } else {
        count as f64 * DOT_PITCH - (DOT_PITCH - DOT_DIAMETER)
    }
}

extern "C" fn size_for_pages(_this: Id, _: Sel, count: isize) -> Size {
    Size {
        width: dots_width(count),
        height: PAGE_CONTROL_HEIGHT,
    }
}

/// Returns the page dot rectangles centred within the control bounds.
fn dot_rects(count: isize, size: Size) -> Vec<Rect> {
    let left = (size.width - dots_width(count)) / 2.0;
    let top = (size.height - DOT_DIAMETER) / 2.0;
    (0..count.max(0))
        .map(|i| Rect::new(left + i as f64 * DOT_PITCH, top, DOT_DIAMETER, DOT_DIAMETER))
        .collect()
}

fn page_pieces(this: Id) -> Vec<Piece> {
    let count = pages(this, 0);
    if count == 0 || (count == 1 && hides_single(this, 0)) {
        return Vec::new();
    }
    let shown = shown_page(this);
    let (dim, bright) = (
        color_of(dot_color(this, 0), DEFAULT_DOT_COLOR),
        color_of(current_dot_color(this, 0), DEFAULT_CURRENT_DOT_COLOR),
    );
    dot_rects(count, size_of(this))
        .into_iter()
        .enumerate()
        .map(|(i, rect)| Piece::Dot(if i as isize == shown { bright } else { dim }, rect))
        .collect()
}

/// Computes the page after a tap at `x`: one page toward whichever side of the current dot was tapped.
fn page_after_tap(current: isize, count: isize, x: f64, size: Size) -> isize {
    let Some(dot) = dot_rects(count, size).get(current as usize).copied() else {
        return current;
    };
    let middle = dot.origin.x + DOT_DIAMETER / 2.0;
    clamp_page(if x < middle { current - 1 } else { current + 1 }, count)
}

/// Handles `UIControl` tracking end on a page control: a tap inside advances or steps back one page.
extern "C" fn page_end_tracking(this: Id, _: Sel, tracked_touch: Id, _event: Id) {
    let location = touch::location_in(tracked_touch, this);
    let size = size_of(this);
    if location.x < 0.0 || location.y < 0.0 || location.x >= size.width || location.y >= size.height {
        return;
    }
    let (current, count) = (current_page(this, 0), pages(this, 0));
    let next = page_after_tap(current, count, location.x, size);
    if next != current {
        set_current_raw(this, 0, next);
        if !defers(this, 0) {
            property_set(this, "displayedPage", next as u64);
        }
        runtime::send(this, "sendActionsForControlEvents:", &[VALUE_CHANGED]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dots are centred and a tap moves one page toward its side of the current dot, never past the ends.
    #[test]
    fn page_taps_move_one_page_toward_their_side() {
        let size = Size {
            width: 100.0,
            height: 36.0,
        };
        let dots = dot_rects(3, size);
        assert_eq!(dots[0], Rect::new(100.0 / 2.0 - 39.0 / 2.0, 14.5, 7.0, 7.0));
        assert_eq!(dots[2].origin.x + DOT_DIAMETER - dots[0].origin.x, 39.0);
        assert_eq!(page_after_tap(1, 3, 10.0, size), 0);
        assert_eq!(page_after_tap(1, 3, 90.0, size), 2);
        assert_eq!(page_after_tap(2, 3, 90.0, size), 2);
        assert_eq!(page_after_tap(0, 3, 0.0, size), 0);
        assert_eq!(clamp_page(7, 3), 2);
        assert_eq!(clamp_page(-1, 0), 0);
    }
}

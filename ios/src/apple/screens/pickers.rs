//! `UIPageControl`'s pages, and the pieces that page controls and pickers draw.
//!
//! Used by `apple::register` to define the class and by `graphics::pictures` (via `pieces`)
//! to draw page dots and picker rows. Uses sibling `controls`, along with `graphics::{drawing, geometry}`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: shared constants, `Piece`, public `pieces` and `register` entry points,
//! `UIPageControl` methods, and tests.

use std::sync::OnceLock;

use super::controls;
use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DOT_DIAMETER: f64 = 7.0;
/// Distance from one page dot's left edge to the next dot's left edge.
const DOT_PITCH: f64 = 16.0;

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
        return Some(controls::page_control::pieces(view));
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
        ],
    );
    controls::page_control::register();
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

/// Returns the page dot rectangles centred within the control bounds.
fn dot_rects(count: isize, size: Size) -> Vec<Rect> {
    let left = (size.width - dots_width(count)) / 2.0;
    let top = (size.height - DOT_DIAMETER) / 2.0;
    (0..count.max(0))
        .map(|i| Rect::new(left + i as f64 * DOT_PITCH, top, DOT_DIAMETER, DOT_DIAMETER))
        .collect()
}

/// Computes the page after a tap at `x`: one page toward whichever side of the current dot was tapped.
pub(super) fn page_after_tap(current: isize, count: isize, x: f64, size: Size) -> isize {
    let Some(dot) = dot_rects(count, size).get(current as usize).copied() else {
        return current;
    };
    let middle = dot.origin.x + DOT_DIAMETER / 2.0;
    clamp_page(if x < middle { current - 1 } else { current + 1 }, count)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// Dots are centred and a tap moves one page toward its side of the current dot, never past the ends.
    #[own_test]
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

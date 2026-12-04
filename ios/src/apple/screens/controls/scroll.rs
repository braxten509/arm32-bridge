//! `UIScrollView` properties, content offset, bounds clamping, and activity queries.
//!
//! Used by `core_data::run_loop` (`tracking`, `set_test_tracking`), `graphics::pictures`
//! (`scrolling`), `screens::touch` (via `scroll_drag`), and sibling modules (`scroll_drag`,
//! `scroll_motion`, `tables`, `collections`).
//!
//! Uses `super::{helpers, scroll_drag, scroll_motion}`, `graphics::geometry`, `screens::views`,
//! `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: axis/traversal constants, test tracking override, crate-internal
//! scroll/tracking queries, `register`, sibling geometry helpers, and `UIScrollView` methods.

use super::helpers::{
    class_is, get_flag, get_float, get_id, insets_property, mark_not_drawn, pair_property, send_point,
    super_init_frame, tell, view_class, Insets,
};
use super::scroll_drag;
use super::scroll_motion::{self, SlideEnd};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::{screen_points, send_rect, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Bit flags for the axes a scroll view can scroll along.
pub(super) const AXIS_HORIZONTAL: u8 = 1;
pub(super) const AXIS_VERTICAL: u8 = 2;
const MAX_ANCESTOR_DEPTH: usize = 256;

#[cfg(test)]
thread_local! {
    /// Forces this thread's main-loop turns into tracking mode (`Some`) or uses live scroll state (`None`).
    static TEST_TRACKING: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Reports whether any scroll view is actively dragging, coasting, or sliding.
pub(crate) fn scrolling() -> bool {
    scroll_drag::any_dragging() || scroll_motion::any_coasting() || scroll_motion::any_sliding()
}

/// Reports whether a scroll view is tracking a scroll interaction.
///
/// Covers active finger drags, coasting, bouncing, and paging settle slides (when UIKit runs
/// the main run loop in `UITrackingRunLoopMode`), excluding animated `-setContentOffset:`.
pub(crate) fn tracking() -> bool {
    #[cfg(test)]
    if let Some(enabled) = TEST_TRACKING.with(|cell| cell.get()) {
        return enabled;
    }
    scroll_drag::any_dragging() || scroll_motion::any_coasting() || scroll_motion::any_decelerating_slide()
}

/// Overrides `tracking()` on the current thread during unit tests.
#[cfg(test)]
pub(crate) fn set_test_tracking(enabled: Option<bool>) {
    TEST_TRACKING.with(|cell| cell.set(enabled));
}

/// Registers the `UIScrollView` class and its geometry, gesture, and deceleration properties.
pub(super) fn register() {
    let scroll = view_class("UIScrollView", "UIView");
    methods(
        scroll,
        &[
            ("initWithFrame:", scroll_init_with_frame as usize),
            ("contentSize", scroll_content_size as usize),
            ("setContentSize:", scroll_set_content_size as usize),
            ("contentOffset", scroll_content_offset as usize),
            ("setContentOffset:", scroll_set_content_offset as usize),
            (
                "setContentOffset:animated:",
                scroll_set_content_offset_animated as usize,
            ),
            ("contentInset", scroll_content_inset as usize),
            ("setContentInset:", scroll_set_content_inset as usize),
            ("scrollIndicatorInsets", scroll_indicator_insets as usize),
            ("setScrollIndicatorInsets:", scroll_set_indicator_insets as usize),
            ("scrollRectToVisible:animated:", scroll_rect_visible as usize),
            ("delegate", scroll_delegate as usize),
            ("setDelegate:", scroll_set_delegate as usize),
            ("isScrollEnabled", scroll_enabled as usize),
            ("setScrollEnabled:", scroll_set_enabled as usize),
            ("isPagingEnabled", scroll_paging as usize),
            ("setPagingEnabled:", scroll_set_paging as usize),
            ("bounces", scroll_bounces as usize),
            ("setBounces:", scroll_set_bounces as usize),
            ("alwaysBounceVertical", scroll_always_vertical as usize),
            ("setAlwaysBounceVertical:", scroll_set_always_vertical as usize),
            ("alwaysBounceHorizontal", scroll_always_horizontal as usize),
            ("setAlwaysBounceHorizontal:", scroll_set_always_horizontal as usize),
            ("showsVerticalScrollIndicator", scroll_shows_vertical as usize),
            ("setShowsVerticalScrollIndicator:", scroll_set_shows_vertical as usize),
            ("showsHorizontalScrollIndicator", scroll_shows_horizontal as usize),
            (
                "setShowsHorizontalScrollIndicator:",
                scroll_set_shows_horizontal as usize,
            ),
            ("zoomScale", scroll_zoom as usize),
            ("setZoomScale:", scroll_set_zoom as usize),
            ("minimumZoomScale", scroll_min_zoom as usize),
            ("setMinimumZoomScale:", scroll_set_min_zoom as usize),
            ("maximumZoomScale", scroll_max_zoom as usize),
            ("setMaximumZoomScale:", scroll_set_max_zoom as usize),
            ("isDragging", scroll_is_dragging as usize),
            ("isTracking", scroll_is_tracking as usize),
            ("isDecelerating", scroll_is_decelerating as usize),
            ("setScrollsToTop:", stubs::ignore_bool as usize),
            ("delaysContentTouches", scroll_delays_content as usize),
            ("setDelaysContentTouches:", scroll_set_delays_content as usize),
            ("canCancelContentTouches", scroll_can_cancel as usize),
            ("setCanCancelContentTouches:", scroll_set_can_cancel as usize),
            (
                "touchesShouldBegin:withEvent:inContentView:",
                scroll_touches_should_begin as usize,
            ),
            (
                "touchesShouldCancelInContentView:",
                scroll_touches_should_cancel as usize,
            ),
            ("setDecelerationRate:", stubs::ignore_double as usize),
            ("setIndicatorStyle:", stubs::ignore_integer as usize),
            ("flashScrollIndicators", stubs::return_nothing as usize),
        ],
    );
}

/// Initializes a `UIScrollView` (or table/collection subclass) and marks it undrawn.
pub(super) extern "C" fn scroll_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    mark_not_drawn(this);
    this
}

/// Returns the bitmask of axes along which `view` can scroll or bounce.
pub(super) fn movable_axes(view: Id) -> u8 {
    let size = view_state(view).frame.size;
    let (width, height) = (
        get_float(view, "contentSize.w", 0.0),
        get_float(view, "contentSize.h", 0.0),
    );
    let mut axes = 0;
    if width > size.width || get_flag(view, "alwaysBounceHorizontal", false) {
        axes |= AXIS_HORIZONTAL;
    }
    if height > size.height || get_flag(view, "alwaysBounceVertical", false) {
        axes |= AXIS_VERTICAL;
    }
    axes
}

/// Lists enclosing enabled scroll views that can scroll, ordered innermost first.
pub(super) fn enclosing_scroll_views(view: Id) -> Vec<(Id, u8)> {
    let mut list = Vec::new();
    let mut current = view;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if current == 0 {
            break;
        }
        if class_is(current, "UIScrollView") && get_flag(current, "scrollEnabled", true) {
            let axes = movable_axes(current);
            if axes != 0 {
                list.push((current, axes));
            }
        }
        current = view_state(current).superview;
    }
    list
}

/// Returns a scroll view's current `contentOffset`, which equals its `bounds.origin`.
pub(super) fn content_offset_of(view: Id) -> Point {
    view_state(view).bounds_origin
}

/// Clamps `offset` between the scroll view's inset start and inset end bounds.
pub(super) fn clamp_content_offset(view: Id, offset: Point) -> Point {
    let size = view_state(view).frame.size;
    let inset: Insets = match property_get(view, "contentInset") {
        Some(pointer) => unsafe { *(pointer as *const Insets) },
        None => Insets::default(),
    };
    let (min_x, max_x) = (
        -inset.left,
        (get_float(view, "contentSize.w", 0.0) - size.width + inset.right).max(-inset.left),
    );
    let (min_y, max_y) = (
        -inset.top,
        (get_float(view, "contentSize.h", 0.0) - size.height + inset.bottom).max(-inset.top),
    );
    Point {
        x: offset.x.clamp(min_x, max_x),
        y: offset.y.clamp(min_y, max_y),
    }
}

pair_property!(
    scroll_content_size,
    scroll_set_content_size,
    Size,
    width,
    height,
    "contentSize.w",
    "contentSize.h"
);
insets_property!(scroll_content_inset, scroll_set_content_inset, "contentInset");
insets_property!(
    scroll_indicator_insets,
    scroll_set_indicator_insets,
    "scrollIndicatorInsets"
);

define_property!(
    scroll_delays_content,
    scroll_set_delays_content,
    "delaysContentTouches",
    bool,
    true
);
define_property!(
    scroll_can_cancel,
    scroll_set_can_cancel,
    "canCancelContentTouches",
    bool,
    true
);
define_property!(scroll_delegate, scroll_set_delegate, "delegate", assign, 0);
define_property!(scroll_enabled, scroll_set_enabled, "scrollEnabled", bool, true);
define_property!(scroll_paging, scroll_set_paging, "pagingEnabled", bool, false);
define_property!(scroll_bounces, scroll_set_bounces, "bounces", bool, true);
define_property!(
    scroll_always_vertical,
    scroll_set_always_vertical,
    "alwaysBounceVertical",
    bool,
    false
);
define_property!(
    scroll_always_horizontal,
    scroll_set_always_horizontal,
    "alwaysBounceHorizontal",
    bool,
    false
);
define_property!(
    scroll_shows_vertical,
    scroll_set_shows_vertical,
    "showsVerticalScrollIndicator",
    bool,
    true
);
define_property!(
    scroll_shows_horizontal,
    scroll_set_shows_horizontal,
    "showsHorizontalScrollIndicator",
    bool,
    true
);
define_property!(scroll_zoom, scroll_set_zoom, "zoomScale", f64, 1.0);
define_property!(scroll_min_zoom, scroll_set_min_zoom, "minimumZoomScale", f64, 1.0);
define_property!(scroll_max_zoom, scroll_set_max_zoom, "maximumZoomScale", f64, 1.0);

extern "C" fn scroll_content_offset(this: Id, _: Sel) -> Point {
    view_state(this).bounds_origin
}

/// Updates `contentOffset` by rounding to screen pixels, calling `-setBounds:`, and notifying the delegate.
///
/// Does nothing when the rounded offset already matches `bounds.origin`. Marks the scroll view
/// for layout so subclasses populating visible rows on scroll update immediately.
extern "C" fn scroll_set_content_offset(this: Id, _: Sel, value: Point) {
    let scale = screen_points().2.max(1.0);
    let value = Point {
        x: (value.x * scale).round() / scale,
        y: (value.y * scale).round() / scale,
    };
    let state = view_state(this);
    if state.bounds_origin == value {
        return;
    }
    send_rect(
        this,
        "setBounds:",
        Rect {
            origin: value,
            size: state.frame.size,
        },
    );
    runtime::send(this, "setNeedsLayout", &[]);
    tell(get_id(this, "delegate"), "scrollViewDidScroll:", &[this]);
}

/// Sets `contentOffset` immediately or starts a 0.3 s animated slide when `animated` is non-zero.
extern "C" fn scroll_set_content_offset_animated(this: Id, _: Sel, offset: Point, animated: u8) {
    if animated == 0 {
        scroll_motion::finish_slide(this);
        send_point(this, "setContentOffset:", offset);
        return;
    }
    if content_offset_of(this) != offset {
        scroll_motion::start_slide(this, offset, SlideEnd::Animation);
    }
}

extern "C" fn scroll_touches_should_begin(_this: Id, _: Sel, _touches: Id, _event: Id, _view: Id) -> bool {
    true
}

/// Returns `NO` for enabled `UIControl` views so dragging a pressed button does not scroll.
extern "C" fn scroll_touches_should_cancel(_this: Id, _: Sel, view: Id) -> bool {
    !(class_is(view, "UIControl") && runtime::send(view, "isEnabled", &[]) & 0xFF != 0)
}

extern "C" fn scroll_rect_visible(_this: Id, _: Sel, _rect: Rect, _animated: u8) {}

extern "C" fn scroll_is_dragging(this: Id, _: Sel) -> bool {
    get_flag(this, "dragging", false)
}

extern "C" fn scroll_is_tracking(this: Id, _: Sel) -> bool {
    get_flag(this, "tracking", false)
}

extern "C" fn scroll_is_decelerating(this: Id, _: Sel) -> bool {
    get_flag(this, "decelerating", false)
}

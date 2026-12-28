//! `UIScrollView` properties, content offset, bounds clamping, and activity queries.
//!
//! Used by `core_data::run_loop` (`tracking`, `set_test_tracking`), `graphics::pictures`
//! (`scrolling`), `screens::touch` (via `scroll_drag`), and sibling modules (`scroll_drag`,
//! `scroll_motion`, `tables`, `collections`).
//!
//! Uses `super::{helpers, scroll_bars, scroll_drag, scroll_gestures, scroll_motion, scroll_zoom}`,
//! `graphics::geometry`, `screens::views`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: axis/traversal constants, test tracking override, crate-internal
//! scroll/tracking queries, `register`, sibling geometry helpers, and `UIScrollView` methods.

use super::bar_items::large_titles;
use super::helpers::{
    class_is, get_flag, get_float, get_id, insets_property, pair_property, send_point, super_init_frame, tell,
    view_class, Insets,
};
use super::refresh_control;
use super::scroll_bars;
use super::scroll_drag;
use super::scroll_gestures;
use super::scroll_motion;
use super::scroll_zoom;
use super::surfaces::scrolled_under_edges;
use super::tabs::covered_below;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::{screen_points, send_rect, view_state};
use crate::apple::shared::object::{changing, methods, tells_itself};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Bit flags for the axes a scroll view can scroll along.
pub(super) const AXIS_HORIZONTAL: u8 = 1;
pub(super) const AXIS_VERTICAL: u8 = 2;
/// `UIScrollViewContentInsetAdjustmentNever`.
const NEVER_ADJUSTS: usize = 2;
const CONTENT_OFFSET: &str = "contentOffset";

#[cfg(feature = "own_tests")]
thread_local! {
    /// Forces this thread's main-loop turns into tracking mode (`Some`) or uses live scroll state (`None`).
    static TEST_TRACKING: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Reports whether any scroll view is actively dragging, coasting, or sliding.
pub fn scrolling() -> bool {
    scroll_drag::any_dragging() || scroll_motion::any_coasting() || scroll_motion::any_sliding()
}

/// Reports whether a scroll view is tracking a scroll interaction.
///
/// Covers active finger drags, coasting, bouncing, and paging settle slides (when UIKit runs
/// the main run loop in `UITrackingRunLoopMode`), excluding animated `-setContentOffset:`.
pub fn tracking() -> bool {
    #[cfg(feature = "own_tests")]
    if let Some(enabled) = TEST_TRACKING.with(|cell| cell.get()) {
        return enabled;
    }
    scroll_drag::any_dragging() || scroll_motion::any_coasting()
}

/// Overrides `tracking()` on the current thread during unit tests.
#[cfg(feature = "own_tests")]
pub fn set_test_tracking(enabled: Option<bool>) {
    TEST_TRACKING.with(|cell| cell.set(enabled));
}

/// Registers the `UIScrollView` class and its geometry, gesture, and deceleration properties.
pub(super) fn register() {
    let scroll = view_class("UIScrollView", "UIView");
    tells_itself(scroll, &[CONTENT_OFFSET]);
    methods(
        scroll,
        &[
            ("initWithFrame:", scroll_init_with_frame as usize),
            ("contentSize", scroll_content_size as usize),
            ("setContentSize:", scroll_resize_content as usize),
            ("contentOffset", scroll_content_offset as usize),
            ("setContentOffset:", scroll_set_content_offset as usize),
            (
                "setContentOffset:animated:",
                scroll_set_content_offset_animated as usize,
            ),
            ("contentInset", scroll_content_inset as usize),
            ("setContentInset:", scroll_change_inset as usize),
            ("scrollIndicatorInsets", scroll_indicator_insets as usize),
            ("setScrollIndicatorInsets:", scroll_set_indicator_insets as usize),
            ("scrollRectToVisible:animated:", scroll_rect_visible as usize),
            ("delegate", scroll_delegate as usize),
            ("setDelegate:", scroll_set_delegate as usize),
            ("isScrollEnabled", scroll_enabled as usize),
            ("setScrollEnabled:", scroll_change_enabled as usize),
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
            ("isDragging", scroll_is_dragging as usize),
            ("isTracking", scroll_is_tracking as usize),
            ("isDecelerating", scroll_is_decelerating as usize),
            ("isScrollAnimating", scroll_is_scroll_animating as usize),
            ("isZoomAnimating", scroll_is_zoom_animating as usize),
            ("stopScrollingAndZooming", scroll_stop_scrolling_and_zooming as usize),
            ("isDirectionalLockEnabled", scroll_directional_lock as usize),
            ("setDirectionalLockEnabled:", scroll_set_directional_lock as usize),
            ("scrollsToTop", scroll_scrolls_to_top as usize),
            ("setScrollsToTop:", scroll_set_scrolls_to_top as usize),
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
            ("decelerationRate", scroll_deceleration_rate as usize),
            ("setDecelerationRate:", scroll_set_deceleration_rate as usize),
            ("indicatorStyle", scroll_indicator_style as usize),
            ("setIndicatorStyle:", scroll_set_indicator_style as usize),
            ("panGestureRecognizer", scroll_gestures::pan_gesture as usize),
            ("pinchGestureRecognizer", scroll_gestures::pinch_gesture as usize),
            ("flashScrollIndicators", scroll_flash_bars as usize),
            ("encodeRestorableStateWithCoder:", scroll_encode_restorable as usize),
            ("decodeRestorableStateWithCoder:", scroll_decode_restorable as usize),
        ],
    );
    scroll_zoom::register(scroll);
}

/// Initializes a `UIScrollView` (or table/collection subclass) with `UIView` frame state.
pub(super) extern "C" fn scroll_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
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

/// Returns a scroll view's current `contentOffset`, which equals its `bounds.origin`.
pub fn content_offset_of(view: Id) -> Point {
    view_state(view).bounds_origin
}

/// The empty room around a scroll view's content: the game's, and what a bar and a refresh control take above.
pub fn insets_around(view: Id) -> Insets {
    let own: Insets = match property_get(view, "contentInset") {
        Some(pointer) => unsafe { *(pointer as *const Insets) },
        None => Insets::default(),
    };
    Insets {
        top: own.top + get_float(view, "barInsetTop", 0.0) + get_float(view, refresh_control::ROOM, 0.0),
        bottom: own.bottom + bar_inset_below(view),
        ..own
    }
}

/// The room a floating tab bar takes below, unless the game adjusts its insets itself or the view only
/// scrolls sideways.
fn bar_inset_below(view: Id) -> f64 {
    let covered = covered_below(view);
    if covered <= 0.0 || runtime::send(view, "contentInsetAdjustmentBehavior", &[]) == NEVER_ADJUSTS {
        return 0.0;
    }
    let size = view_state(view).frame.size;
    let sideways =
        get_float(view, "contentSize.w", 0.0) > size.width && get_float(view, "contentSize.h", 0.0) <= size.height;
    if sideways {
        0.0
    } else {
        covered
    }
}

/// Clamps `offset` between the scroll view's inset start and inset end bounds.
pub fn clamp_content_offset(view: Id, offset: Point) -> Point {
    let size = view_state(view).frame.size;
    let inset = insets_around(view);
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

extern "C" fn scroll_change_enabled(this: Id, selector: Sel, enabled: u8) {
    scroll_set_enabled(this, selector, enabled);
    scroll_gestures::enabled_changed(this, enabled != 0);
}

/// Moves a scroll view at rest back when it shows a place past the end of its content.
pub fn stay_within_end(view: Id) {
    let moving = |name: &str| runtime::send(view, name, &[]) & 0xFF != 0;
    if moving("isDragging") || moving("isDecelerating") {
        return;
    }
    let offset = view_state(view).bounds_origin;
    let inside = clamp_content_offset(view, offset);
    let target = Point {
        x: offset.x.min(inside.x),
        y: offset.y.min(inside.y),
    };
    if target != offset {
        send_point(view, "setContentOffset:", target);
    }
}

pub(super) extern "C" fn scroll_resize_content(this: Id, selector: Sel, size: Size) {
    scroll_set_content_size(this, selector, size);
    if !scroll_zoom::is_placing(this) {
        stay_within_end(this);
        scroll_bars::follow(this);
    }
}

extern "C" fn scroll_change_inset(this: Id, selector: Sel, inset: Insets) {
    scroll_set_content_inset(this, selector, inset);
    stay_within_end(this);
    scroll_bars::follow(this);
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
    "scrollIndicatorInsets",
    |scroll: Id| {
        // The older name sets those of both indicators at once.
        let insets = property_get(scroll, "scrollIndicatorInsets").unwrap_or(0);
        property_set(scroll, "verticalIndicatorInsets", insets);
        property_set(scroll, "horizontalIndicatorInsets", insets);
        scroll_bars::follow(scroll);
    }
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
    scroll_keep_shows_vertical,
    "showsVerticalScrollIndicator",
    bool,
    true
);
define_property!(
    scroll_shows_horizontal,
    scroll_keep_shows_horizontal,
    "showsHorizontalScrollIndicator",
    bool,
    true
);
extern "C" fn scroll_content_offset(this: Id, _: Sel) -> Point {
    view_state(this).bounds_origin
}

/// Updates `contentOffset` by rounding to screen pixels, calling `-setBounds:`, and notifying the delegate.
///
/// Does nothing when the rounded offset already matches `bounds.origin`. Marks the scroll view
/// for layout so subclasses populating visible rows on scroll update immediately.
extern "C" fn scroll_set_content_offset(this: Id, _: Sel, value: Point) {
    let scale = screen_points().2.max(1.0);
    // Adding zero turns the -0.0 of a rounded small number into 0.
    let value = Point {
        x: (value.x * scale).round() / scale + 0.0,
        y: (value.y * scale).round() / scale + 0.0,
    };
    let state = view_state(this);
    if state.bounds_origin == value {
        return;
    }
    let bounds = Rect {
        origin: value,
        size: state.frame.size,
    };
    // Slides, drags and scrolling to a place all end up here, and Apple tells of each.
    changing(this, CONTENT_OFFSET, || send_rect(this, "setBounds:", bounds));
    scroll_bars::follow(this);
    refresh_control::scrolled(this);
    scrolled_under_edges(this);
    runtime::send(this, "setNeedsLayout", &[]);
    let watcher = get_id(this, "barWatcher");
    if watcher != 0 {
        large_titles::scrolled(watcher, this);
    }
    let tabs_watcher = get_id(this, "tabWatcher");
    if tabs_watcher != 0 {
        super::tabs::scrolled(tabs_watcher, this);
    }
    tell(get_id(this, "delegate"), "scrollViewDidScroll:", &[this]);
}

/// Sets `contentOffset` immediately or starts a 0.3 s animated slide when `animated` is non-zero.
extern "C" fn scroll_set_content_offset_animated(this: Id, _: Sel, offset: Point, animated: u8) {
    if animated == 0 {
        scroll_motion::finish_slide(this);
        scroll_motion::stop_coast(this);
        send_point(this, "setContentOffset:", offset);
        return;
    }
    if content_offset_of(this) != offset {
        scroll_motion::start_slide(this, offset);
    }
}

/// Scrolls to `offset` the way a game would ask for it.
pub fn scroll_to_offset(view: Id, offset: Point, animated: bool) {
    let selector = runtime::sel("setContentOffset:animated:");
    if let Some(found) = runtime::imp_for(view, selector) {
        let method: extern "C" fn(Id, Sel, Point, u8) = unsafe { std::mem::transmute(found) };
        method(view, selector, offset, u8::from(animated));
    }
}

extern "C" fn scroll_set_shows_vertical(this: Id, selector: Sel, shows: u8) {
    scroll_keep_shows_vertical(this, selector, shows);
    scroll_bars::shows_changed(this);
}

extern "C" fn scroll_set_shows_horizontal(this: Id, selector: Sel, shows: u8) {
    scroll_keep_shows_horizontal(this, selector, shows);
    scroll_bars::shows_changed(this);
}

extern "C" fn scroll_flash_bars(this: Id, _: Sel) {
    scroll_bars::flash(this);
}

extern "C" fn scroll_touches_should_begin(_this: Id, _: Sel, _touches: Id, _event: Id, _view: Id) -> bool {
    true
}

/// Returns `NO` for enabled `UIControl` views so dragging a pressed button does not scroll.
extern "C" fn scroll_touches_should_cancel(_this: Id, _: Sel, view: Id) -> bool {
    !(class_is(view, "UIControl") && runtime::send(view, "isEnabled", &[]) & 0xFF != 0)
}

define_property!(
    scroll_directional_lock,
    scroll_set_directional_lock,
    "directionalLockEnabled",
    bool,
    false
);
define_property!(
    scroll_scrolls_to_top,
    scroll_set_scrolls_to_top,
    "scrollsToTop",
    bool,
    true
);
define_property!(
    scroll_deceleration_rate,
    scroll_set_deceleration_rate,
    "decelerationRate",
    f64,
    0.998
);
define_property!(
    scroll_indicator_style,
    scroll_set_indicator_style,
    "indicatorStyle",
    isize,
    0
);

extern "C" fn scroll_rect_visible(this: Id, _: Sel, rect: Rect, animated: u8) {
    let state = view_state(this);
    let mut offset = state.bounds_origin;
    let size = state.frame.size;
    let inset = insets_around(this);
    // The part under the insets does not count as seen.
    if rect.origin.x < offset.x + inset.left {
        offset.x = rect.origin.x - inset.left;
    } else if rect.origin.x + rect.size.width > offset.x + size.width - inset.right {
        offset.x = rect.origin.x + rect.size.width - size.width + inset.right;
    }
    if rect.origin.y < offset.y + inset.top {
        offset.y = rect.origin.y - inset.top;
    } else if rect.origin.y + rect.size.height > offset.y + size.height - inset.bottom {
        offset.y = rect.origin.y + rect.size.height - size.height + inset.bottom;
    }
    let target = clamp_content_offset(this, offset);
    scroll_set_content_offset_animated(this, 0, target, animated);
}

extern "C" fn scroll_is_dragging(this: Id, _: Sel) -> bool {
    get_flag(this, "dragging", false)
}

extern "C" fn scroll_is_tracking(this: Id, _: Sel) -> bool {
    scroll_gestures::has_finger(this)
}

extern "C" fn scroll_is_decelerating(this: Id, _: Sel) -> bool {
    get_flag(this, "decelerating", false)
}

const RESTORE_OFFSET_X: &str = "UIScrollViewContentOffsetX";
const RESTORE_OFFSET_Y: &str = "UIScrollViewContentOffsetY";

extern "C" fn scroll_encode_restorable(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let offset = content_offset_of(this);
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let encode: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(implementation) };
        let x_key = crate::apple::core_data::string::hand_out(RESTORE_OFFSET_X);
        let y_key = crate::apple::core_data::string::hand_out(RESTORE_OFFSET_Y);
        encode(coder, selector, offset.x, x_key);
        encode(coder, selector, offset.y, y_key);
    }
}

extern "C" fn scroll_decode_restorable(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let x_key = crate::apple::core_data::string::hand_out(RESTORE_OFFSET_X);
    let y_key = crate::apple::core_data::string::hand_out(RESTORE_OFFSET_Y);
    if runtime::send(coder, "containsValueForKey:", &[x_key]) & 0xFF == 0
        && runtime::send(coder, "containsValueForKey:", &[y_key]) & 0xFF == 0
    {
        return;
    }
    let selector = runtime::sel("decodeDoubleForKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let decode: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(implementation) };
        let offset = Point {
            x: decode(coder, selector, x_key),
            y: decode(coder, selector, y_key),
        };
        send_point(this, "setContentOffset:", offset);
    }
}

extern "C" fn scroll_is_scroll_animating(this: Id, _: Sel) -> bool {
    scroll_motion::is_sliding(this) || scroll_motion::is_coasting(this)
}

extern "C" fn scroll_is_zoom_animating(this: Id, _: Sel) -> bool {
    scroll_zoom::is_zoom_animating(this)
}

extern "C" fn scroll_stop_scrolling_and_zooming(this: Id, _: Sel) {
    scroll_motion::stop_motion(this);
    scroll_zoom::stop_zoom(this);
    property_set(this, "dragging", 0);
    property_set(this, "tracking", 0);
    scroll_bars::scrolling_ended(this);
}

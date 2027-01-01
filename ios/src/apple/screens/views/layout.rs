//! Deferred `UIView` layout passes, autoresizing masks, and `-drawRect:` display passes.
//!
//! Used by `views::mod` (re-exporting `layout_pass`, `display_pass`, `display_tree`,
//! `draws_itself`), `views::{view, hierarchy, window}`, `core_data::run_loop`, and
//! `graphics::pictures`.
//!
//! Uses `super::{screen, view, window}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::screens::controls`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout/display flags and guard type, public pass entry points,
//! submodule layout helpers, autoresizing math, display rendering, and `UIView` method registration.

use super::state::{mark_display_pending, send_rect, take_display_pending, view_state, view_state_raw};
use std::sync::atomic::{AtomicBool, Ordering};

use super::screen::screen_points;
use super::updates;
use super::view::{view_bounds, view_content_mode, view_content_scale, view_hidden, view_layer};
use super::window::drawn_windows;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::display as layer_display;
use crate::apple::graphics::{drawing, glkit};
use crate::apple::screens::controls;
use crate::apple::screens::traits::Look;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MAX_LAYOUT_DEPTH: usize = 256;
const CONTENT_MODE_REDRAW: isize = 3;
const AUTORESIZE_FLEXIBLE_LEFT: u64 = 1;
const AUTORESIZE_FLEXIBLE_WIDTH: u64 = 2;
const AUTORESIZE_FLEXIBLE_RIGHT: u64 = 4;
const AUTORESIZE_FLEXIBLE_TOP: u64 = 8;
const AUTORESIZE_FLEXIBLE_HEIGHT: u64 = 16;
const AUTORESIZE_FLEXIBLE_BOTTOM: u64 = 32;
/// A place this close under a whole pixel is on it.
const PIXEL_SLACK: f64 = 1e-6;

/// Some view was marked for layout since the last layout pass.
static LAYOUT_PENDING: AtomicBool = AtomicBool::new(false);
struct ActiveLayout(Id);

impl Drop for ActiveLayout {
    fn drop(&mut self) {
        view_state_raw(self.0).layout_active = false;
    }
}

/// Runs the main run loop's deferred layout pass over all shown windows.
pub fn layout_pass() {
    super::appearance_queue::run_before_layout();
    updates::update_marked();
    if LAYOUT_PENDING.swap(false, Ordering::SeqCst) {
        for window in drawn_windows() {
            controls::refresh(window);
            lay_out_tree(window, 0);
        }
    }
    controls::surfaces::settle();
    super::appearance_queue::after_layout();
}

/// Runs the display pass over all shown windows so marked views draw into their layers.
pub fn display_pass() {
    if take_display_pending() {
        for window in drawn_windows() {
            display_tree(window);
        }
    }
}

/// Draws the visible views marked for display, and gives marked layers their `-display`.
///
/// A view is drawn this way when its class overrides `-drawRect:`.
/// Hidden views keep their display mark until shown again.
pub fn display_tree(view: Id) {
    if view_hidden(view, 0) {
        return;
    }
    let marked = std::mem::replace(&mut view_state_raw(view).needs_display, false);
    let layer = view_state(view).layer;
    // A view that draws may have had only its layer marked.
    let redraw = marked || (layer != 0 && layer_display::marked(layer));
    if redraw && !glkit::display_instead(view) && draws_itself(view) {
        // One that answers `displayLayer:` is sent that, never `drawRect:`.
        if layer != 0 && runtime::responds(view, "displayLayer:") {
            layer_display::mark(layer);
        } else {
            draw_view(view);
        }
    }
    if layer != 0 {
        layer_display::display_marked(layer);
    }
    for child in view_state(view).subviews.clone() {
        display_tree(child);
    }
}

/// Asks visible GL, Metal, and custom-draw views across all shown windows to redraw.
///
/// Used as the fallback when Android replaces the window surface and the last presented frame
/// cannot be re-presented directly.
pub fn request_redraw() {
    fn mark(view: Id, depth: usize) {
        if view == 0 || depth > MAX_LAYOUT_DEPTH || view_hidden(view, 0) {
            return;
        }
        let layer = view_layer(view, 0);
        let layer_draws = layer != 0
            && (runtime::is_kind_of(layer, runtime::class_named("CAEAGLLayer"))
                || runtime::is_kind_of(layer, runtime::class_named("CAMetalLayer")));
        if layer_draws || has_screen_scale(view) {
            runtime::send(view, "setNeedsDisplay", &[]);
        }
        for child in view_state(view).subviews.clone() {
            mark(child, depth + 1);
        }
    }
    for window in drawn_windows() {
        mark(window, 0);
    }
    crate::apple::graphics::pictures::draw_soon();
}

/// Reports whether `view`'s class overrides `-drawRect:` (plain `UIView` draws nothing).
pub fn draws_itself(view: Id) -> bool {
    runtime::imp_for(view, runtime::sel("drawRect:")).is_some_and(|imp| imp != view_draw_rect as usize)
        && !controls::label_draws_plainly(view)
}

/// The ready-made game views, which are as sharp as the screen from the start.
const GAME_VIEWS: [&str; 4] = ["MTKView", "GLKView", "SKView", "SCNView"];

/// Reports whether `view` starts with the screen's scale: it draws itself, or is a ready-made game view.
pub(crate) fn has_screen_scale(view: Id) -> bool {
    draws_itself(view)
        || GAME_VIEWS
            .iter()
            .any(|name| runtime::is_kind_of(view, runtime::class_named(name)))
}

/// Registers layout and display Objective-C methods on `UIView`.
pub(super) fn register_methods(view_class: Class) {
    methods(
        view_class,
        &[
            ("setNeedsDisplay", view_set_needs_display as usize),
            ("setNeedsDisplayInRect:", view_set_needs_display_in_rect as usize),
            ("drawRect:", view_draw_rect as usize),
            ("setNeedsLayout", view_set_needs_layout as usize),
            ("layoutIfNeeded", view_layout_if_needed as usize),
            ("layoutSubviews", view_layout_subviews as usize),
        ],
    );
}

/// Has the run loop lay out soon, though no view is marked yet.
pub(in crate::apple::screens) fn layout_wanted() {
    LAYOUT_PENDING.store(true, Ordering::SeqCst);
}

pub(in crate::apple::screens) fn set_needs_layout(view: Id) {
    if view != 0 {
        view_state_raw(view).needs_layout = true;
        LAYOUT_PENDING.store(true, Ordering::SeqCst);
    }
}

/// Requests layout after a hierarchy or size change unless `view` is already mid-layout.
pub(super) fn request_layout_for_change(view: Id) {
    if view != 0 && !view_state(view).layout_active {
        set_needs_layout(view);
    }
}

/// Handles a view resize: marks display if redraw-mode, requests layout, and autoresizing subviews.
pub(super) fn resized_view(view: Id, old: Size) {
    if view_content_mode(view, 0) == CONTENT_MODE_REDRAW {
        view_set_needs_display(view, 0);
    }
    request_layout_for_change(view);
    request_layout_for_change(view_state(view).superview);
    if property_get(view, "autoresizes").is_none_or(|value| value != 0) {
        let new = view_state(view).frame.size;
        for child in view_state(view).subviews.clone() {
            let mask = property_get(child, "autoresizing").unwrap_or(0);
            // Rules place it, whatever its mask says.
            if mask != 0 && !view_state(child).automatic.is_placed_by_rules() {
                let frame = on_pixels(autoresized(view_state(child).frame, mask, old, new), mask);
                send_rect(child, "setFrame:", frame);
            }
        }
    }
}

/// Lays out marked views in `view`'s subtree, each superview before its subviews.
pub(super) fn lay_out_tree(view: Id, depth: usize) {
    if view == 0 || depth > MAX_LAYOUT_DEPTH || view_state(view).layout_active {
        return;
    }
    controls::refresh(view);
    // Keep the guard through child layout, since child sizing can invalidate
    // its parent. Clean parents stay inactive and still accept those changes.
    let _active = if std::mem::take(&mut view_state_raw(view).needs_layout) {
        view_state_raw(view).layout_active = true;
        let active = ActiveLayout(view);
        lay_out(view);
        Some(active)
    } else {
        None
    };
    for child in view_state(view).subviews.clone() {
        lay_out_tree(child, depth + 1);
    }
}

/// Computes a subview's resized frame from its `UIViewAutoresizing` mask.
///
/// Flexible margins and dimensions on each axis share the superview size delta proportionally
/// to their previous sizes (or evenly when all flexible parts are zero).
fn autoresized(frame: Rect, mask: u64, old: Size, new: Size) -> Rect {
    fn axis(start: f64, length: f64, old: f64, new: f64, flexible: [bool; 3]) -> (f64, f64) {
        let parts = [start, length, old - start - length];
        let flexible_total: f64 = (0..3).filter(|&i| flexible[i]).map(|i| parts[i]).sum();
        let count = flexible.iter().filter(|&&flag| flag).count() as f64;
        if count == 0.0 {
            return (start, length);
        }
        let change = new - old;
        let share = |i: usize| match (flexible[i], flexible_total != 0.0) {
            (false, _) => 0.0,
            (true, true) => change * parts[i] / flexible_total,
            (true, false) => change / count,
        };
        (start + share(0), length + share(1))
    }
    let (x, width) = axis(
        frame.origin.x,
        frame.size.width,
        old.width,
        new.width,
        [
            mask & AUTORESIZE_FLEXIBLE_LEFT != 0,
            mask & AUTORESIZE_FLEXIBLE_WIDTH != 0,
            mask & AUTORESIZE_FLEXIBLE_RIGHT != 0,
        ],
    );
    let (y, height) = axis(
        frame.origin.y,
        frame.size.height,
        old.height,
        new.height,
        [
            mask & AUTORESIZE_FLEXIBLE_TOP != 0,
            mask & AUTORESIZE_FLEXIBLE_HEIGHT != 0,
            mask & AUTORESIZE_FLEXIBLE_BOTTOM != 0,
        ],
    );
    Rect::new(x, y, width, height)
}

/// The part of a frame that moved or grew, cut to whole pixels and never less than nothing.
fn on_pixels(frame: Rect, mask: u64) -> Rect {
    let scale = screen_points().2;
    let cut = |value: f64, flexible: u64| match mask & flexible {
        0 => value,
        _ => (value * scale + PIXEL_SLACK).floor() / scale,
    };
    let across = AUTORESIZE_FLEXIBLE_LEFT | AUTORESIZE_FLEXIBLE_WIDTH | AUTORESIZE_FLEXIBLE_RIGHT;
    let down = AUTORESIZE_FLEXIBLE_TOP | AUTORESIZE_FLEXIBLE_HEIGHT | AUTORESIZE_FLEXIBLE_BOTTOM;
    Rect::new(
        cut(frame.origin.x, across),
        cut(frame.origin.y, down),
        cut(frame.size.width, across).max(0.0),
        cut(frame.size.height, down).max(0.0),
    )
}

fn lay_out(view: Id) {
    let _look = Look::of(view);
    let controller = property_get(view, "viewController").unwrap_or(0) as Id;
    updates::update(controller);
    updates::update(view);
    if controller != 0 {
        let step = "viewWillLayoutSubviews";
        let step = updates::watched(controller, step, "_viewWillLayoutSubviewsTracked");
        runtime::send(controller, step, &[]);
    }
    controls::place_children(view);
    let plain = runtime::imp_for(view, runtime::sel("layoutSubviews")) == Some(view_layout_subviews as usize);
    let step = if plain {
        "layoutSubviews"
    } else {
        updates::watched(view, "layoutSubviews", "_layoutSubviewsTracked")
    };
    runtime::send(view, step, &[]);
    if controller != 0 {
        runtime::send(controller, "viewDidLayoutSubviews", &[]);
    }
}

fn draw_view(view: Id) {
    let _look = Look::of(view);
    let bounds = view_bounds(view, 0);
    let layer = view_layer(view, 0);
    if !(bounds.size.width > 0.0 && bounds.size.height > 0.0) {
        runtime::send(layer, "setContents:", &[0]);
        return;
    }
    let scale = view_content_scale(view, 0);
    let picture = drawing::draw_picture(bounds.size, scale, bounds.origin, || {
        send_rect(view, updates::watched(view, "drawRect:", "_drawRectTracked:"), bounds)
    });
    let set_scale = runtime::sel("setContentsScale:");
    if let Some(implementation) = runtime::imp_for(layer, set_scale) {
        let function: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        function(layer, set_scale, scale);
    }
    runtime::send(layer, "setContents:", &[picture]);
    counted::release(picture);
}

extern "C" fn view_draw_rect(_this: Id, _selector: Sel, _rect: Rect) {}

extern "C" fn view_set_needs_display(this: Id, _selector: Sel) {
    view_state_raw(this).needs_display = true;
    mark_display_pending();
}

extern "C" fn view_set_needs_display_in_rect(this: Id, _selector: Sel, _rect: Rect) {
    view_set_needs_display(this, 0);
}

/// Places the views that rules place. `lay_out` did so before, for views that do not call this,
/// but game code may have changed rules since.
extern "C" fn view_layout_subviews(this: Id, _selector: Sel) {
    controls::refresh(this);
    controls::place_children(this);
}

extern "C" fn view_set_needs_layout(this: Id, _selector: Sel) {
    set_needs_layout(this);
}

extern "C" fn view_layout_if_needed(this: Id, _selector: Sel) {
    controls::refresh(this);
    controls::take_own_size(this);
    lay_out_tree(this, 0);
}

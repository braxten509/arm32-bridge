//! `UIView` subview hierarchy, window moves, sizing, hit-testing, and coordinate conversion.
//!
//! Used by `views::mod` (re-exporting `window_of`, `detach`, `convert_rect`), `views::view`
//! (`register_methods`), `views::window`, `views::presentation`, and `graphics::pictures`.
//!
//! Uses `super::{controller, layout, screen, view, window}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::media`, `crate::apple::screens::touch`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: hierarchy constants, public tree/coordinate helpers (`window_of`,
//! `detach`, `convert_rect`), internal attachment and method registration, subview/sizing
//! Objective-C methods, and coordinate-conversion Objective-C methods.

use super::controller::linked_controller_view;
use super::layout::{has_screen_scale, mark_display_pending, request_layout_for_change};
use super::responder::resign_if_first_responder;
use super::screen::{current_geometry, screen_points, Geometry};
use super::view::{send_rect, view_frame, view_state, view_state_mut, view_state_raw};
use super::window::{appeared, appearing, disappeared, disappearing, on_screen, take_out};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::media::media;
use crate::apple::screens::controls;
use crate::apple::screens::{gestures, touch, traits};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const MAX_HIERARCHY_DEPTH: usize = 256;

/// Walks superviews to find the enclosing `UIWindow` of `view`, or `0` when detached.
pub(crate) fn window_of(view: Id) -> Id {
    let mut current = view;
    let window_class = runtime::class_named("UIWindow");
    for _ in 0..MAX_HIERARCHY_DEPTH {
        if current == 0 {
            return 0;
        }
        let class = lock().class_of(current);
        if lock().is_subclass(class, window_class) {
            return current;
        }
        current = view_state(current).superview;
    }
    0
}

/// Removes `view` from its superview list and releases the superview's retained reference.
pub(crate) fn detach(view: Id) {
    detach_from_window(view, 0);
}

fn detach_from_window(view: Id, new_window: Id) -> bool {
    let parent = view_state(view).superview;
    if parent != 0 {
        let old_window = window_of(parent);
        if old_window != new_window {
            resign_if_first_responder(view, old_window);
        }
        let current_parent = view_state(view).superview;
        if current_parent != parent {
            // A delegate can move the view while ending editing. Respect that move.
            return current_parent == 0;
        }
        view_state_mut(parent).subviews.retain(|&child| child != view);
        view_state_mut(view).superview = 0;
        request_layout_for_change(parent);
        counted::release(view);
    }
    true
}

/// Returns the smallest rectangle enclosing all four transformed corners of `rect`.
pub(crate) fn convert_rect(transform: Transform, rect: Rect) -> Rect {
    let (left, top, right, bottom) = (
        rect.origin.x,
        rect.origin.y,
        rect.origin.x + rect.size.width,
        rect.origin.y + rect.size.height,
    );
    let corners =
        [(left, top), (right, top), (left, bottom), (right, bottom)].map(|(x, y)| geometry::apply(transform, x, y));
    let (min_x, max_x) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.0), high.max(corner.0))
        });
    let (min_y, max_y) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.1), high.max(corner.1))
        });
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Registers subview, sizing, hit-testing, and coordinate-conversion methods on `UIView`.
pub(super) fn register_methods(view_class: Class) {
    methods(
        view_class,
        &[
            ("addSubview:", view_add_subview as usize),
            ("insertSubview:atIndex:", view_insert_subview as usize),
            ("insertSubview:aboveSubview:", view_insert_above as usize),
            ("insertSubview:belowSubview:", view_insert_below as usize),
            ("removeFromSuperview", view_remove_from_superview as usize),
            ("dealloc", view_dealloc as usize),
            ("bringSubviewToFront:", view_bring_to_front as usize),
            ("sendSubviewToBack:", view_send_to_back as usize),
            ("subviews", view_subviews as usize),
            ("superview", view_superview as usize),
            ("window", view_window as usize),
            ("isDescendantOfView:", view_is_descendant as usize),
            ("viewWithTag:", view_with_tag as usize),
            ("sizeToFit", view_size_to_fit as usize),
            ("sizeThatFits:", view_size_that_fits as usize),
            ("hitTest:withEvent:", view_hit_test as usize),
            ("pointInside:withEvent:", view_point_inside as usize),
            ("convertPoint:fromView:", view_convert_point_from as usize),
            ("convertPoint:toView:", view_convert_point_to as usize),
            ("convertRect:fromView:", view_convert_rect_from as usize),
            ("convertRect:toView:", view_convert_rect_to as usize),
        ],
    );
}

/// Notifies `view` and its subtree of a window move (`Some(window)` for will, `None` for did).
///
/// A view that draws itself gets the screen's scale with every window, whatever it had before.
pub(super) fn tell_window_move(view: Id, window: Option<Id>) {
    let layer = view_state(view).layer;
    if window.is_some_and(|window| window != 0) && layer != 0 && has_screen_scale(view) {
        property_set(layer, "contentsScale", screen_points().2.to_bits());
    }
    match window {
        Some(window) => runtime::send(view, "willMoveToWindow:", &[window]),
        None => runtime::send(view, "didMoveToWindow", &[]),
    };
    for child in view_state(view).subviews.clone() {
        tell_window_move(child, window);
    }
    if window.is_none() && window_of(view) != 0 {
        controls::scroll_view_came(view);
        controls::controller_joined_window(view);
    }
}

pub(super) fn controller_child_frame(
    geometry: Geometry,
    parent_size: Size,
    child_frame: Rect,
    child_transform: Transform,
    linked: bool,
) -> Option<Rect> {
    let (wide, high, _) = geometry.oriented;
    let (short, long, _) = geometry.reported;
    let landscape_parent = parent_size.height == high && parent_size.width > high && parent_size.width <= wide;
    let full_screen_child = child_frame.origin.x == 0.0
        && child_frame.origin.y == 0.0
        && child_frame.size.width == short
        && child_frame.size.height == long;
    if linked && geometry.legacy && wide > high && landscape_parent && full_screen_child && child_transform == IDENTITY
    {
        Some(Rect::new(0.0, 0.0, wide, high))
    } else {
        None
    }
}

pub(in crate::apple::screens) fn attach(parent: Id, view: Id, index: Option<usize>) {
    attach_with_geometry(parent, view, index, current_geometry());
}

pub(super) fn attach_with_geometry(parent: Id, view: Id, index: Option<usize>, geometry: Geometry) {
    if view == 0 || parent == 0 {
        return;
    }
    // Layout code may add its content view again. If it is already on top,
    // nothing moved: invalidating layout here would make that layout repeat.
    if index.is_none() && view_state(view).superview == parent && view_state(parent).subviews.last() == Some(&view) {
        // Controller links can be established after the first attachment.
        correct_controller_child_frame(parent, view, geometry);
        return;
    }
    // Controllers whose views come on screen or leave it with this one hear
    // it before (will) and after (did), as in UIKit.
    let (was_shown, will_show) = (on_screen(view), on_screen(parent));
    let leaving = if was_shown && !will_show {
        disappearing(view)
    } else {
        Vec::new()
    };
    let arriving = if !was_shown && will_show {
        appearing(view)
    } else {
        Vec::new()
    };
    // The move hooks (a view put back in its own superview only changes place).
    let old_parent = view_state(view).superview;
    let moving = old_parent != parent;
    let (old_window, new_window) = (
        if old_parent != 0 { window_of(old_parent) } else { 0 },
        window_of(parent),
    );
    // As UIKit's _addSubview:positioned:relativeTo: (0x59f27): the window
    // hooks for the whole subtree first, then the old superview's
    // willRemoveSubview:, then willMoveToSuperview:.
    if moving {
        if old_window != new_window {
            tell_window_move(view, Some(new_window));
        }
        if old_parent != 0 {
            runtime::send(old_parent, "willRemoveSubview:", &[view]);
        }
        runtime::send(view, "willMoveToSuperview:", &[parent]);
    }
    if moving {
        controls::leaving(view);
    }
    // Another parent may have another look for it.
    let traits_before = (moving && traits::has_overrides()).then(|| traits::remember(view));
    // The new superview holds it before the old one lets go.
    counted::retain(view);
    let tint = controls::chosen_tint(view);
    if !detach_from_window(view, new_window) {
        counted::release(view);
        return;
    }
    let list = &mut view_state_mut(parent).subviews;
    match index {
        Some(position) => list.insert(position.min(list.len()), view),
        None => list.push(view),
    }
    view_state_mut(view).superview = parent;
    correct_controller_child_frame(parent, view, geometry);
    if moving {
        controls::joined(view);
        controls::tint_moved(view, tint);
    }
    request_layout_for_change(view);
    request_layout_for_change(parent);
    if moving {
        if old_window != new_window {
            if new_window != 0 {
                mark_subtree_needs_display(view, 0);
            }
            tell_window_move(view, None);
        }
        runtime::send(view, "didMoveToSuperview", &[]);
        runtime::send(parent, "didAddSubview:", &[view]);
    }
    if let Some(before) = traits_before {
        traits::tell_changes(before);
    }
    disappeared(leaving);
    appeared(arriving);
}

/// Marks `view` and its descendants for display when joining a window.
fn mark_subtree_needs_display(view: Id, depth: usize) {
    if view == 0 || depth > MAX_HIERARCHY_DEPTH {
        return;
    }
    view_state_raw(view).needs_display = true;
    mark_display_pending();
    for child in view_state(view).subviews.clone() {
        mark_subtree_needs_display(child, depth + 1);
    }
}

pub(super) extern "C" fn view_convert_point_from(this: Id, _selector: Sel, point: Point, other: Id) -> Point {
    convert_point(conversion(other, this, this), point)
}

pub(super) extern "C" fn view_convert_point_to(this: Id, _selector: Sel, point: Point, other: Id) -> Point {
    convert_point(conversion(this, other, this), point)
}

pub(super) extern "C" fn view_convert_rect_from(this: Id, _selector: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(conversion(other, this, this), rect)
}

pub(super) extern "C" fn view_convert_rect_to(this: Id, _selector: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(conversion(this, other, this), rect)
}

/// A point of one view as another has it.
pub(in crate::apple::screens) fn convert_point_between(from: Id, to: Id, point: Point) -> Point {
    convert_point(conversion(from, to, from), point)
}

/// A rectangle of one view as another has it.
pub(in crate::apple::screens) fn convert_rect_between(from: Id, to: Id, rect: Rect) -> Rect {
    convert_rect(conversion(from, to, from), rect)
}

fn correct_controller_child_frame(parent: Id, view: Id, geometry: Geometry) {
    let parent_size = view_state(parent).frame.size;
    let child_frame = view_state(view).frame;
    let child_transform = view_state(view).transform;
    if let Some(frame) = controller_child_frame(geometry, parent_size, child_frame, child_transform, true) {
        let parent_controller = property_get(parent, "viewController").unwrap_or(0) as Id;
        if linked_controller_view(parent_controller, parent, view) {
            send_rect(view, "setFrame:", frame);
        }
    }
}

/// Returns `sibling`'s index after `view` is removed from `this`'s subview list.
fn sibling_place(this: Id, view: Id, sibling: Id) -> Option<usize> {
    let list = &view_state(this).subviews;
    list.iter()
        .filter(|&&child| child != view)
        .position(|&child| child == sibling)
}

/// Converts a view's coordinates to screen points (`0` means `beside`'s window or root view).
fn to_screen(view: Id, beside: Id) -> Transform {
    if view != 0 {
        return touch::view_to_screen(view);
    }
    let mut top = beside;
    for _ in 0..MAX_HIERARCHY_DEPTH {
        match view_state(top).superview {
            0 => break,
            parent => top = parent,
        }
    }
    if top == 0 {
        IDENTITY
    } else {
        touch::window_to_screen(top)
    }
}

/// Builds the coordinate transform from `from` into `to` (either may be nil).
fn conversion(from: Id, to: Id, receiver: Id) -> Transform {
    // Without a window there is nothing "nil" could stand for.
    if (from == 0 || to == 0) && runtime::send(receiver, "window", &[]) == 0 {
        return IDENTITY;
    }
    let back = geometry::invert(to_screen(to, receiver)).unwrap_or(IDENTITY);
    geometry::concat(to_screen(from, receiver), back)
}

pub(super) fn convert_point(transform: Transform, point: Point) -> Point {
    let (x, y) = geometry::apply(transform, point.x, point.y);
    Point { x, y }
}

extern "C" fn view_add_subview(this: Id, _selector: Sel, view: Id) {
    attach(this, view, None);
}

extern "C" fn view_insert_subview(this: Id, _selector: Sel, view: Id, index: isize) {
    attach(this, view, Some(index.max(0) as usize));
}

extern "C" fn view_insert_above(this: Id, _selector: Sel, view: Id, sibling: Id) {
    attach(this, view, sibling_place(this, view, sibling).map(|index| index + 1));
}

extern "C" fn view_insert_below(this: Id, _selector: Sel, view: Id, sibling: Id) {
    attach(this, view, sibling_place(this, view, sibling));
}

/// Releases subviews when a game view's `[super dealloc]` reaches `-[UIView dealloc]`.
extern "C" fn view_dealloc(this: Id, _selector: Sel) {
    controls::ended(this);
    controls::forget_scrolling(this);
    gestures::view_ended(this);
    for subview in view_state(this).subviews.clone() {
        detach(subview);
    }
}

extern "C" fn view_remove_from_superview(this: Id, _selector: Sel) {
    let tint = controls::chosen_tint(this);
    // Held meanwhile: its superview may have been the last to hold it.
    counted::retain(this);
    take_out(this);
    controls::tint_moved(this, tint);
    counted::release(this);
    media::view_removed(this);
}

extern "C" fn view_bring_to_front(this: Id, _selector: Sel, view: Id) {
    let list = &mut view_state_mut(this).subviews;
    if let Some(index) = list.iter().position(|&child| child == view) {
        list.remove(index);
        list.push(view);
    }
}

extern "C" fn view_send_to_back(this: Id, _selector: Sel, view: Id) {
    let list = &mut view_state_mut(this).subviews;
    if let Some(index) = list.iter().position(|&child| child == view) {
        list.remove(index);
        list.insert(0, view);
    }
}

extern "C" fn view_subviews(this: Id, _selector: Sel) -> Id {
    collections::array_from(&view_state(this).subviews.clone())
}

extern "C" fn view_superview(this: Id, _selector: Sel) -> Id {
    view_state(this).superview
}

extern "C" fn view_window(this: Id, _selector: Sel) -> Id {
    window_of(this)
}

/// Reports whether `this` equals `other` or is nested inside `other`.
extern "C" fn view_is_descendant(this: Id, _selector: Sel, other: Id) -> bool {
    let mut current = this;
    for _ in 0..MAX_HIERARCHY_DEPTH {
        if current == 0 || other == 0 {
            return false;
        }
        if current == other {
            return true;
        }
        current = view_state(current).superview;
    }
    false
}

extern "C" fn view_with_tag(this: Id, _selector: Sel, tag: isize) -> Id {
    fn search(view: Id, tag: isize) -> Id {
        if property_get(view, "tag").map(|value| value as isize).unwrap_or(0) == tag {
            return view;
        }
        for child in view_state(view).subviews.clone() {
            let found = search(child, tag);
            if found != 0 {
                return found;
            }
        }
        0
    }
    search(this, tag)
}

extern "C" fn view_size_that_fits(this: Id, _selector: Sel, _size: Size) -> Size {
    view_state(this).frame.size
}

/// Resizes `this` to `-sizeThatFits:` via `-setFrame:` (or `-setBounds:` when transformed).
extern "C" fn view_size_to_fit(this: Id, _selector: Sel) {
    let selector = runtime::sel("sizeThatFits:");
    let Some(implementation) = runtime::imp_for(this, selector) else {
        return;
    };
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(implementation) };
    let size = fits(this, selector, view_state(this).frame.size);
    if view_state(this).transform == IDENTITY {
        let frame = view_frame(this, 0);
        send_rect(
            this,
            "setFrame:",
            Rect {
                origin: frame.origin,
                size,
            },
        );
    } else {
        send_rect(
            this,
            "setBounds:",
            Rect {
                origin: view_state(this).bounds_origin,
                size,
            },
        );
    }
}

extern "C" fn view_hit_test(this: Id, _selector: Sel, point: Point, event: Id) -> Id {
    touch::view_hit_test(this, point, event)
}

extern "C" fn view_point_inside(this: Id, _selector: Sel, point: Point, _event: Id) -> bool {
    touch::view_point_inside(this, point)
}

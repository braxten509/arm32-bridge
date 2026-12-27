//! `UIPageViewController` and `UISplitViewController`: controllers that show other controllers' views.
//!
//! Used by `super::register`. Uses `controls::helpers`, `core_data`, `graphics`, `screens`,
//! `shared` and `apple_objects::runtime`.
//!
//! `paging` turns pages by finger or by the program, with `curling` for a book. `split` keeps columns side by
//! side on a wide screen and one at a time on a narrow one, placed by `split_layout`, with `split_drag` for
//! the swipe.
//!
//! Main parts, in order: the parts, `register`, and what the parts share.

mod curling;
mod paging;
mod split;
mod split_drag;
mod split_layout;

use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::screens::views::load_default_view;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `UIPageViewController` and `UISplitViewController`.
pub(super) fn register() {
    paging::register();
    split::register();
}

/// Handles a container controller's view joining a window (such as collapsing a narrow split).
pub(in crate::apple::screens) fn view_joined_window(view: Id) {
    split_layout::view_joined_window(view);
}

/// Loads a container controller's nib or storyboard view when present, falling back to a plain view.
fn load_container_view(this: Id) {
    if crate::apple::screens::storyboard::has_interface_file(this) {
        crate::apple::screens::storyboard::controller_load_view(this, 0);
    }
    if get_id(this, "view") == 0 {
        load_default_view(this);
    }
}

/// Sends `addChildViewController:` and `didMoveToParentViewController:`, unless it is a child already.
fn adopt(parent: Id, child: Id) {
    if child == 0 || runtime::send(child, "parentViewController", &[]) == parent {
        return;
    }
    runtime::send(parent, "addChildViewController:", &[child]);
    runtime::send(child, "didMoveToParentViewController:", &[parent]);
}

/// Takes a child and its view away from `parent`.
fn abandon(parent: Id, child: Id) {
    if child == 0 || runtime::send(child, "parentViewController", &[]) != parent {
        return;
    }
    runtime::send(child, "willMoveToParentViewController:", &[0]);
    if runtime::send(child, "isViewLoaded", &[]) & 0xFF != 0 {
        runtime::send(runtime::send(child, "view", &[]), "removeFromSuperview", &[]);
    }
    runtime::send(child, "removeFromParentViewController", &[]);
}

/// Where a gesture is in a view.
fn location_of(gesture: Id, view: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    match runtime::imp_for(gesture, selector) {
        Some(imp) => {
            // SAFETY: `-[UIGestureRecognizer locationInView:]`.
            let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
            ask(gesture, selector, view)
        }
        None => Point::default(),
    }
}

/// A pan's `translationInView:` or `velocityInView:`.
fn motion_of(gesture: Id, name: &str, view: Id) -> Point {
    let selector = runtime::sel(name);
    match runtime::imp_for(gesture, selector) {
        Some(imp) => {
            // SAFETY: both methods of `UIPanGestureRecognizer` take a view and answer a `CGPoint`.
            let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
            ask(gesture, selector, view)
        }
        None => Point::default(),
    }
}

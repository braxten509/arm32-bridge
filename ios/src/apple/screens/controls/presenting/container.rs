//! The view a shown screen lies in, over what was there before, and the shade below it.
//!
//! Used by `super::{register, showing, sheets, popovers, old_popovers}`. Uses `super::controller`,
//! `controls::helpers`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `make`, the shade, laying out, and touches.

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{colored, get_flag, get_id, new_view_named, view_class};
use crate::apple::screens::views::{allows_cross_shape, convert_point_between};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UITransitionView";
const SHADE: &str = "UIDimmingView";
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS: usize = 2 | 16;
/// Kept by a container: who is told about its layout, and who about taps beside the screen in it.
const OWNER: &str = "presentation";
/// Kept by a container that lets touches beside its screen through.
const LETS_THROUGH: &str = "letsThrough";

pub(super) fn register() {
    methods(
        view_class(CLASS, "UIView"),
        &[
            ("layoutSubviews", lay_out as usize),
            ("hitTest:withEvent:", hit_test as usize),
        ],
    );
    methods(view_class(SHADE, "UIView"), &[("tapped:", tapped as usize)]);
}

/// A new container that tells `owner` about its layout; the caller has it.
pub(super) fn make(owner: Id, frame: Rect) -> Id {
    let view = new_view_named(CLASS, frame);
    runtime::send(view, "setAutoresizingMask:", &[FILLS]);
    if allows_cross_shape() {
        property_set(view, "gamebridgeOverlay", 1);
    }
    property_set(view, OWNER, owner as u64);
    view
}

/// Nobody is told any more; its owner may be gone.
pub(super) fn let_go(container: Id) {
    property_set(container, OWNER, 0);
    let shade = get_id(container, "shade");
    if shade != 0 {
        property_set(shade, OWNER, 0);
    }
}

/// Puts a shade of black this dark at the bottom of a container; a tap on it tells `owner`.
pub(super) fn add_shade(container: Id, owner: Id, darkness: f64) -> Id {
    let shade = new_view_named(SHADE, super::transition::room_in(container));
    runtime::send(shade, "setAutoresizingMask:", &[FILLS]);
    if darkness > 0.0 {
        let color = colored([0.0, 0.0, 0.0, darkness]);
        runtime::send(shade, "setBackgroundColor:", &[color]);
    }
    property_set(shade, OWNER, owner as u64);
    let class = runtime::class_named("UITapGestureRecognizer");
    let recognizer = runtime::send(class, "alloc", &[]);
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[shade, runtime::sel("tapped:")]);
    runtime::send(shade, "addGestureRecognizer:", &[recognizer]);
    counted::release(recognizer);
    runtime::send(container, "insertSubview:atIndex:", &[shade, 0]);
    property_set_object(container, "shade", shade);
    counted::release(shade);
    shade
}

/// Whether what lies beside the screen in a container can still be touched, below it.
pub(super) fn let_through(container: Id, does: bool) {
    property_set(container, LETS_THROUGH, does.into());
}

/// A tap beside the screen.
extern "C" fn tapped(this: Id, _: Sel, _recognizer: Id) {
    let owner = get_id(this, OWNER);
    if owner != 0 {
        runtime::send(owner, "gamebridgeTappedBeside", &[]);
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let owner = get_id(this, OWNER);
    if owner != 0 && runtime::responds(owner, "containerViewWillLayoutSubviews") {
        runtime::send(owner, "containerViewWillLayoutSubviews", &[]);
        runtime::send(owner, "containerViewDidLayoutSubviews", &[]);
    }
}

/// Touches beside the screen stay in the container, unless they are to go on to what lies below, or to a view
/// that is named to have them.
extern "C" fn hit_test(this: Id, selector: Sel, point: Point, event: Id) -> Id {
    type HitTest = extern "C" fn(Id, Sel, Point, Id) -> Id;
    let find = |view: Id, class: Id, point: Point| -> Id {
        let found = if class == 0 {
            runtime::imp_for(view, selector)
        } else {
            runtime::lock().lookup(class, selector)
        };
        found.map_or(0, |found| {
            // SAFETY: `hitTest:withEvent:` has that shape.
            let ask: HitTest = unsafe { std::mem::transmute(found) };
            ask(view, selector, point, event)
        })
    };
    let hit = find(this, runtime::class_named("UIView"), point);
    let is_beside = hit == this || (hit != 0 && hit == get_id(this, "shade"));
    if !is_beside {
        return hit;
    }
    let owner = get_id(this, OWNER);
    if owner != 0 && runtime::responds(owner, "passthroughViews") {
        let views = runtime::send(owner, "passthroughViews", &[]);
        for view in if views == 0 {
            Vec::new()
        } else {
            collections::array_items(views)
        } {
            let found = find(view, 0, convert_point_between(this, view, point));
            if found != 0 {
                return found;
            }
        }
    }
    if get_flag(this, LETS_THROUGH, false) {
        0
    } else {
        hit
    }
}

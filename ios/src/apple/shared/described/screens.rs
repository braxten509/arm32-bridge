//! What described classes need that are screens, views or layers.
//!
//! Used by `super`. Uses `crate::apple::shared::properties` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `leave`, for a screen that closes by itself, and `start_shown`, for new views and layers.

use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

/// Closes a screen that nobody else closes, and tells its listener so.
pub(super) fn leave(this: Id, key: &'static str, before: &[&str], after: &[&str]) {
    let tell = |messages: &[&str]| {
        let listener = property_get(this, key).unwrap_or(0) as Id;
        for message in messages {
            if listener != 0 && runtime::responds(listener, message) {
                runtime::send(listener, message, &[this]);
            }
        }
    };
    tell(before);
    // The game may have closed it itself by now.
    if runtime::send(this, "presentingViewController", &[]) != 0 {
        runtime::send(this, "dismissViewControllerAnimated:completion:", &[0, 0]);
    }
    tell(after);
}

/// Lets a new view or layer begin as its parent class does; other objects need nothing of the kind.
pub(super) fn start_shown(object: Id) {
    let view = runtime::class_named("UIView");
    let layer = runtime::class_named("CALayer");
    let (starts_view, starts_layer) = (runtime::sel("initWithFrame:"), runtime::sel("init"));
    let (is_view, start) = {
        let mut state = lock();
        let class = state.class_of(object);
        if state.is_subclass(class, view) {
            (true, state.lookup(view, starts_view))
        } else if state.is_subclass(class, layer) {
            (false, state.lookup(layer, starts_layer))
        } else {
            return;
        }
    };
    let Some(start) = start else { return };
    if is_view {
        // SAFETY: `initWithFrame:` takes a rectangle and answers the view.
        let start: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(start) };
        start(object, starts_view, Rect::new(0.0, 0.0, 0.0, 0.0));
    } else {
        // SAFETY: `init` takes nothing and answers the layer.
        let start: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(start) };
        start(object, starts_layer);
    }
}

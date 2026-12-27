//! Loads page and split view controller settings from the storyboard.
//!
//! Used by nib decoding for controller containers.
//! Uses the existing containment and view controller setters.
//! Main parts, in order: registration, page decoding, and split decoding.

use super::coder::{bool_for, integer_for, object_for, own_send, super_init_with_coder};
use crate::apple::screens::views::property_set;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("UIPageViewController"),
        &[("initWithCoder:", page as usize)],
    );
    methods(
        runtime::class_named("UISplitViewController"),
        &[("initWithCoder:", split as usize)],
    );
}

extern "C" fn page(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UIPageViewController", coder);
    for (key, stored) in [
        ("UITransitionStyle", "transitionStyle"),
        ("UINavigationOrientation", "navigationOrientation"),
        ("UISpineLocation", "spineLocation"),
    ] {
        if let Some(value) = integer_for(coder, key) {
            property_set(this, stored, value as u64);
        }
    }
    if let Some(value) = bool_for(coder, "UIDoubleSided") {
        own_send(this, "setDoubleSided:", &[usize::from(value)]);
    }
    if let Some(controllers) = children(coder) {
        runtime::send(
            this,
            "setViewControllers:direction:animated:completion:",
            &[controllers, 0, 0, 0],
        );
    }
    this
}

extern "C" fn split(this: Id, _: Sel, coder: Id) -> Id {
    let this = super_init_with_coder(this, "UISplitViewController", coder);
    if let Some(controllers) = children(coder) {
        own_send(this, "setViewControllers:", &[controllers]);
    }
    if let Some(value) = bool_for(coder, "UIPresentsWithGesture") {
        own_send(this, "setPresentsWithGesture:", &[usize::from(value)]);
    }
    this
}

fn children(coder: Id) -> Option<Id> {
    object_for(coder, "UIViewControllers").or_else(|| object_for(coder, "UIChildViewControllers"))
}

//! Dragging, dropping and pasting in text fields and text views, and `UIPasteControl`.
//!
//! Used by `controls::register`, `controls::drag_and_drop`, `controls::menus` (paste) and `screens::typing`. Uses
//! `super::helpers`, `screens::typing`, `services::system` and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`, when a text view takes part, and helpers they share.

mod drag;
mod drop;
mod paste;
mod preview_renderer;

pub(super) use paste::paste_through_delegate;

use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};

const DRAG: &str = "textDragInteraction";
const DROP: &str = "textDropInteraction";

pub(super) fn register() {
    drag::register();
    drop::register();
    paste::register();
    preview_renderer::register();
}

fn is_text(view: Id) -> bool {
    runtime::is_kind_of(view, runtime::class_named("UITextView"))
        || runtime::is_kind_of(view, runtime::class_named("UITextField"))
}

/// The interaction of a class that a text view has, added to it the first time it is wanted.
fn interaction(view: Id, key: &'static str, class: &str) -> Id {
    let known = get_id(view, key);
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let made = runtime::send(made, "initWithDelegate:", &[view]);
    property_set_object(view, key, made);
    counted::release(made);
    runtime::send(view, "addInteraction:", &[made]);
    made
}

/// Has a text view or field take part in dragging and dropping, as soon as either may happen.
pub(in crate::apple::screens) fn join(view: Id) {
    if !is_text(view) {
        return;
    }
    let drag = interaction(view, DRAG, "UIDragInteraction");
    runtime::send(drag, "setEnabled:", &[1]);
    interaction(view, DROP, "UIDropInteraction");
}

/// Once something is selected it can be dragged.
pub(crate) fn selection_made(view: Id, is_empty: bool) {
    if !is_empty {
        join(view);
    }
}

/// An object of one of this module's own classes, autoreleased.
fn new_value(class: &str) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(class)))
}

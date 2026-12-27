//! Formatting text: `UITextFormattingViewController` and its values, and applying a change to a text view.
//!
//! Used by `controls::register`, `controls::menus` (the commands on a text) and `controls::input_views`, which shows
//! the panel in the keyboard's place. Uses `super::{helpers, fonts}`, `screens::typing` and `shared`.
//!
//! Main parts, in order: the submodules, `register`, and what other parts ask.

mod applying;
mod coordinator;
mod panel;
mod values;

use crate::apple_objects::runtime::Id;

pub(crate) use panel::{dismiss, shown_for};

pub(super) fn register() {
    values::register();
    panel::register();
    applying::register();
    coordinator::register();
}

/// Whether a program lets the player change how a text view's letters look.
pub(crate) fn may_format(view: Id) -> bool {
    applying::may_format(view)
}

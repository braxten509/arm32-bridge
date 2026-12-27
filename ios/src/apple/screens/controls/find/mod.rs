//! Find and replace in text: `UIFindInteraction`, its sessions, `UITextSearching` for text views, and the find bar.
//!
//! Used by `controls::register`, `controls::menus` (the commands a text can do) and `controls::text_kit`, which draws
//! the found places anew when it lays out. Uses `screens::typing`, `super::{helpers, menus}` and `shared`.
//!
//! Main parts, in order: the submodules, `register`, and what other parts ask.

mod interaction;
mod navigator;
mod searching;
mod sessions;

use crate::apple_objects::runtime::Id;

pub(crate) use searching::{forget, redraw};

pub(super) fn register() {
    sessions::register();
    searching::register();
    interaction::register();
    navigator::register();
}

/// Whether a text view lets the player search in it.
pub(crate) fn is_enabled(view: Id) -> bool {
    searching::is_enabled(view)
}

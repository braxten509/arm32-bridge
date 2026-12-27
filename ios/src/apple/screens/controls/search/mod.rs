//! Searching: `UISearchBar`, `UISearchTextField` with its tokens, `UISearchController` and suggestions.
//!
//! Used by `controls::register`. Uses `controls`, `core_data`, `graphics`, `screens`, `shared` and
//! `apple_objects::runtime`.
//!
//! The bar forwards its text field's doings to its delegate; a search controller follows the same bar and
//! lays its results over the screen below.
//!
//! Main parts, in order: the parts, `register`, and the controller of a bar.

mod bar;
mod bar_events;
mod controller;
mod field;
mod suggestions;

use crate::apple::screens::controls::helpers::get_id;
use crate::apple_objects::runtime::Id;

/// Registers the search classes; after the text fields.
pub(super) fn register() {
    field::register();
    bar::register();
    suggestions::register();
    controller::register();
}

/// The search controller that owns a search bar, or 0.
fn controller_of(bar: Id) -> Id {
    get_id(bar, "searchController")
}

/// Whether a navigation item's search is going on and has taken the title's place.
pub(in crate::apple::screens::controls) fn takes_title_room(controller: Id) -> bool {
    controller != 0 && controller::hides_navigation(controller)
}

/// Repositions the search overlay after a navigation bar moves or resizes the search bar.
pub(in crate::apple::screens::controls) fn bar_moved(controller: Id) {
    if controller != 0 {
        controller::refresh_overlay(controller);
    }
}

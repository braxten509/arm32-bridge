//! TextKit: text stores, layout managers and containers, and the text view that shows them.
//!
//! Used by `screens::controls::register`. Uses `graphics::drawing`'s text layout, `core_data::text_storage`,
//! `screens::{typing, views}` and `shared`.
//!
//! Main parts, in order: the submodules, `register`.
//!
//! One glyph index stands for one UTF-16 unit of the text, as in Apple's own answers.

mod containers;
mod items;
mod manager;
mod manager_answers;
mod manager_changes;
mod manager_drawing;
mod settled;
mod view;
mod view_found;
mod view_places;
mod view_showing;
mod view_touches;

pub(crate) use view::{replace_typed, selection_changed};
pub(super) use view_places::selection_rect_objects;
pub(crate) use view_touches::word_around;

pub(super) fn register() {
    containers::register();
    manager::register();
    manager_answers::register();
    manager_changes::register();
    manager_drawing::register();
    view::register();
    items::register();
}

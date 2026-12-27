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
mod text_kit_two_blocks;
mod text_kit_two_content;
mod text_kit_two_fragments;
mod text_kit_two_layout;
mod text_kit_two_lines;
mod text_kit_two_ranges;
mod text_kit_two_segments;
mod text_kit_two_selection;
mod text_kit_two_selection_value;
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
    text_kit_two_ranges::register();
    text_kit_two_content::register();
    text_kit_two_blocks::register();
    text_kit_two_fragments::register();
    text_kit_two_layout::register();
    text_kit_two_lines::register();
    text_kit_two_selection_value::register();
    text_kit_two_selection::register();
}

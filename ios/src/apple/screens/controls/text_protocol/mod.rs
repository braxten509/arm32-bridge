//! The rest of `UITextInput` for text fields and text views: marked text, moving by direction, and word breaking.
//!
//! Used by `controls::register`, `controls::field_looks` and `screens::typing`. Uses `super::{fonts, text_kit}`,
//! `screens::typing` and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`, and what other parts ask.

mod field_places;
mod marked;
mod moving;
mod placeholders;
mod tokenizer;

pub(super) use field_places::{caret as field_caret, highlight as field_highlight};
pub(super) use marked::{field_underline, marked as marked_range_units};
pub(crate) use marked::{replaces_marked, selection_moved, set_marked_region};

use crate::apple_objects::runtime;

pub(super) fn register() {
    for class in ["UITextField", "UITextView"] {
        let class = runtime::class_named(class);
        marked::register(class);
        moving::register(class);
        placeholders::register(class);
    }
    field_places::register(runtime::class_named("UITextField"));
    tokenizer::register();
}

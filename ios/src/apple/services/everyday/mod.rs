//! Smaller everyday classes games lean on: settings kept in tables, friendly texts, undo, file access, speech.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::shared`.
//!
//! Main parts, in order: the submodules and `register`.

pub use gamebridge_base::apple::services::everyday::relative_date_formatter;

mod file_access;
mod friendly_texts;
mod names;
mod names_reading;
mod setting_classes;
mod setting_screens;
mod speech;
mod undo;

/// Registers every class of this folder.
pub fn register() {
    setting_classes::register();
    setting_screens::register();
    file_access::register();
    friendly_texts::register();
    relative_date_formatter::register();
    names::register();
    speech::register();
    undo::register();
}

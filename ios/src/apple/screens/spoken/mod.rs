//! Accessibility: what a program says about its views, and what the phone's settings tell it back.
//!
//! Used by `screens::register_late` and `loader::android` (the phone's settings). Uses its own parts.
//!
//! Main parts, in order: `large_content` (the large copy of a bar item), `properties` (what objects
//! say of themselves), `rotors` (ways to move through content), `settings` (the phone's switches and
//! the C functions), and `register`.

mod large_content;
mod properties;
mod rotors;
pub mod settings;

pub use settings::{set_announcer, set_device_settings};

pub(super) fn register(registry: &mut crate::loader::symbols::Registry) {
    properties::register();
    rotors::register();
    large_content::register();
    settings::register(registry);
}

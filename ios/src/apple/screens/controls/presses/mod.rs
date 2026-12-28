//! Keys of a real keyboard: presses along the responder chain, shortcuts, and typing and moving in text by key.
//!
//! Used by `modern::register` and `loader::java_text`, which gets the keys from the phone. Uses `screens::{typing,
//! views}`, `super::menus` for the menu bar's shortcuts, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, the modifier bits, `register`.

mod commands;
pub mod delivery;
mod objects;
mod text_keys;
mod usage;

#[cfg(target_os = "android")]
pub use delivery::cancel_all;
pub(crate) use delivery::keyboard_seen;
pub use delivery::{hardware_key, KeyFromPhone};

/// Modifier bits of `UIKeyModifierFlags`.
pub(crate) mod modifiers {
    pub(crate) const CAPS_LOCK: isize = 1 << 16;
    pub(crate) const SHIFT: isize = 1 << 17;
    pub(crate) const CONTROL: isize = 1 << 18;
    pub(crate) const ALTERNATE: isize = 1 << 19;
    pub(crate) const COMMAND: isize = 1 << 20;
    pub(crate) const NUMERIC_PAD: isize = 1 << 21;
}

pub(super) fn register() {
    objects::register();
    commands::register();
    delivery::register();
}

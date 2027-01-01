//! Writing by hand and by machine: conversations, suggestions, Writing Tools, Scribble, the Pencil and dictation.
//!
//! Used by `controls::register` and `controls::presses`, which gets the stylus buttons. Uses `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`, and the interactions that are in views.

mod conversation;
mod pencil;
mod writing_tools;

#[cfg(target_os = "android")]
pub(super) use pencil::cancel_stylus;
pub(super) use pencil::stylus_key;

pub(super) fn register() {
    conversation::register();
    writing_tools::register();
    pencil::register();
}

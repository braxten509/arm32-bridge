//! Printing: print formatters and page renderers, print information and paper, printers and their picker.
//!
//! Used by `controls::register`. Formatters and renderers lay pages out and draw them, and the phone's own print
//! screen prints them. Uses `super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`.

mod formatters;
mod information;
pub mod interaction;
mod pages;
mod printers;
mod renderer;

pub use interaction::{lay_out, print_screen_closed, set_print_screen, PrintEnd, PrintScreen};

pub(super) fn register() {
    information::register();
    formatters::register();
    renderer::register();
    printers::register();
    interaction::register();
}

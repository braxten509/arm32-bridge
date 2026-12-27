//! What a window scene can do besides holding windows: turning, asking for windows, links, layout.
//!
//! Used by `screens::register_late` and `loader::android` (`set_turn_screen`). Uses its own parts.
//!
//! Main parts, in order: `activation` (asking for and closing windows), `arrangement` (the two-view
//! container), `geometry` (which way the interface faces), `links`, `turning`, and `register`.

mod activation;
mod arrangement;
mod geometry;
mod links;
mod turning;

pub use geometry::set_turn_screen;

pub(super) fn register() {
    geometry::register();
    activation::register();
    links::register();
    turning::register();
    arrangement::register();
}

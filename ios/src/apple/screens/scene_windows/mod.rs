//! What a window scene can do besides holding windows: turning, asking for windows, links, layout.
//!
//! Used by `screens::register_late`, `screens::views` (a screen that appears, the phone's own orientation) and
//! `loader::android` (`set_turn_screen`, `screen_shows`). Uses its own parts.
//!
//! Main parts, in order: `activation` (asking for and closing windows), `arrangement` (the two-view
//! container), `geometry` (which way the interface faces), `links`, `turning`, and `register`.

mod activation;
mod arrangement;
pub mod geometry;
mod links;
mod turning;

pub(super) use geometry::face_an_allowed_way;
pub use geometry::{rebind_screen, screen_shows, set_turn_screen};
pub(super) use turning::phone_held;
pub use turning::screen_resized;

pub(super) fn register() {
    geometry::register();
    activation::register();
    links::register();
    turning::register();
    arrangement::register();
}

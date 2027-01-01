//! Screen-space layer picture synthesis, caching, and Core Animation group compositing.
//!
//! Used by `drawing/mod.rs`, `drawing/text/`, and `apple::graphics::pictures` to turn rounded
//! backgrounds, borders, gradients, shape layers, CGImages, and masked or shadowed groups into
//! cached PNGs at the screen's pixel scale. Uses `drawing`'s bitmap canvas, `shapes::Outline`,
//! `render::content_rect`, and `apple::graphics::pictures` scene types.
//!
//! Main parts, in order: job submodules (`backdrop`, `bounds`, `cache`, `composite`, `fingerprint`, `group`,
//! `layer_pictures`), companion tests, public re-exports, and drawing-internal re-exports.

mod backdrop;
mod bounds;
mod cache;
mod composite;
mod fingerprint;
mod group;
pub mod layer_pictures;

#[cfg(feature = "own_tests")]
mod compose_tests;

pub use backdrop::{backdrop_picture, image_of_pictures, merged_picture, mixed_picture, takes_away};
pub use cache::{new_screen_check, only_made};
pub use group::group_pictures;
pub use layer_pictures::{box_picture, cg_cut_picture, cg_picture, cg_size, gradient_picture, shape_picture};

pub(super) use composite::blur;
pub(super) use fingerprint::fingerprint;

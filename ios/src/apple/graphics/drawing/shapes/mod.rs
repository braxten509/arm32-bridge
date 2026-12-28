//! Core Graphics paths, stroking, blend modes, drawing settings, and data providers.
//!
//! Used by `drawing/mod.rs`, `drawing/render`, `drawing/compose`, `drawing/text`, and
//! `apple::graphics::bezier` for `CGPath`, `UIBezierPath`, `CGContext` path/state APIs,
//! PDF/Porter-Duff blending, `CGDataProvider`, and `CGImageCreate`/`CGImageMaskCreate`.
//!
//! Main parts, in order: job submodules (`blend`, `booleans`, `canvas_drawing`, `consumers`,
//! `context_state`, `coverage`, `outline`, `path_regions`, `paths`, `providers`, `stroke`),
//! companion tests, public and drawing-internal
//! re-exports, and `register()`.

mod blend;
mod booleans;
mod canvas_drawing;
mod consumers;
mod context_state;
mod coverage;
mod outline;
mod path_extras;
mod path_regions;
mod path_views;
mod path_walk;
pub mod paths;
mod providers;
mod reversed;
mod stroke;

#[cfg(feature = "own_tests")]
mod shapes_tests;

use crate::loader::symbols::Registry;

pub use blend::{BLEND_CLEAR, BLEND_COPY, BLEND_NORMAL};
pub use consumers::write_consumer;
pub use outline::Outline;
pub(in crate::apple::graphics::drawing) use outline::PathCommand;
pub use paths::{
    clip_path_in, fill_path_in, new_path, path_append, path_apply, path_arc, path_bounds, path_close, path_contains,
    path_copy, path_current, path_curve, path_is_empty, path_line, path_move, path_oval, path_points, path_quad,
    path_rect, path_round_box, path_rounded_rect, stroke_path_in, StrokeStyle,
};
pub use providers::{provider_bytes, release_provider, retain_provider};
pub use reversed::path_reversed;

pub(super) use blend::{clear_source_counts, composite};
pub(super) use context_state::{begin_layer_in, end_layer_in, set_blend_mode, set_shadow_and_alpha_in};
pub(super) use coverage::Cover;
pub(super) use path_extras::{append_cubic_curve, append_quad_curve, path_from_outline, stroked_outline};
pub use path_views::{path_lines, path_words};
pub(super) use paths::draw_path_on;
pub(super) use providers::{image_create, make_bytes_provider, picture_provider};
pub(super) use stroke::Pen;

/// Registers Core Graphics path, context state, drawing, color, provider, consumer, and image functions.
pub fn register(registry: &mut Registry) {
    booleans::register(registry);
    canvas_drawing::register(registry);
    consumers::register(registry);
    context_state::register(registry);
    path_extras::register(registry);
    path_walk::register(registry);
    paths::register(registry);
    providers::register(registry);
}

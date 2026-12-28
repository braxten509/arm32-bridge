//! Glass, shaped corners, content carried under the bars and fading scroll edges.
//!
//! Used by `super::register`, `super::visual_effects`, `screens::pointer` and `screens::views::layout_pass`
//! (through `settle`). Uses its own parts.
//!
//! Main parts, in order: `corners`, `extension_view`, `glass`, `motion`, `scroll_edges`, `register` and
//! `settle`.

pub(crate) mod corners;
mod extension_view;
pub(crate) mod glass;
pub(crate) mod motion;
mod scroll_edges;
pub(super) use scroll_edges::scrolled as scrolled_under_edges;

pub(super) fn register() {
    corners::register();
    glass::register();
    extension_view::register();
    scroll_edges::register();
}

/// Fits shaped corners and glass to views that changed size since they were last drawn.
pub(crate) fn settle() {
    corners::settle();
    glass::settle();
}

//! UIKit string measuring, glyph drawing, and cached label text rendering.
//!
//! Used by `drawing/mod.rs`, `drawing/compose`, and `apple::graphics::pictures` to register
//! `NSString` `UIStringDrawing` methods, measure and render `UILabel`/`UIButton` text looks, and
//! cache rendered text PNGs across screens. Uses `ttf_parser`, `drawing`'s `Canvas`, and `shapes`.
//!
//! Main parts, in order: job submodules (`fonts`, `labels`, `layout`, `string_drawing`),
//! companion tests, public re-exports, and the drawing-internal `look_bitmap` re-export.

mod fonts;
mod labels;
mod layout;
mod string_drawing;

#[cfg(test)]
mod text_tests;

pub use labels::{text_box, text_pictures, TextLook};
pub use string_drawing::register;

pub(super) use labels::look_bitmap;

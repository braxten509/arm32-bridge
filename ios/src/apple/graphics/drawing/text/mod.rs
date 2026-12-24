//! UIKit string measuring, glyph drawing, and cached label text rendering.
//!
//! Used by `drawing/mod.rs`, `drawing/compose`, and `apple::graphics::pictures` to register
//! `NSString` `UIStringDrawing` methods, measure and render `UILabel`/`UIButton` text looks, and
//! cache rendered text PNGs across screens. Uses `ttf_parser`, `drawing`'s `Canvas`, and `shapes`.
//!
//! Main parts, in order: job submodules (`attribute_drawing`, `fonts`, `labels`, `layout`, `string_drawing`),
//! companion tests, public re-exports, and the drawing-internal `look_bitmap` re-export.

mod attribute_drawing;
mod fonts;
mod labels;
mod layout;
mod string_drawing;

#[cfg(test)]
mod text_tests;

pub(crate) use fonts::{
    all_available_fonts, is_bold_name, is_custom_font_registered, load_face_from_bytes, load_face_from_path,
    loaded_face_named, register_custom_font, system_loaded_face, unregister_custom_font, LoadedFace,
};
pub use labels::{text_box, text_pictures, TextLook};
pub use string_drawing::register;

pub(super) use labels::look_bitmap;

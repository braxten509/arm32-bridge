//! UIKit string measuring, glyph drawing, and cached label text rendering.
//!
//! Used by `drawing/mod.rs`, `drawing/compose`, and `apple::graphics::pictures` to register
//! `NSString` `UIStringDrawing` methods, measure and render `UILabel`/`UIButton` text looks, and
//! cache rendered text PNGs across screens. Uses `ttf_parser`, `drawing`'s `Canvas`, and `shapes`.
//!
//! Main parts, in order: job submodules in the order of their names,
//! companion tests, and public re-exports.

mod apple_fonts;
mod attribute_drawing;
mod carets;
mod font_traits;
mod fonts;
mod labels;
mod layout;
mod letter_widths;
mod letters;
mod painting;
mod pieces;
mod string_drawing;
mod styles;
mod system_faces;
mod system_fonts;

#[cfg(feature = "own_tests")]
mod text_tests;

pub(crate) use apple_fonts::{families, family_of, names_in, Measures};
pub(crate) use carets::letter_at;
pub(crate) use carets::letters_between;
pub(crate) use carets::Letter;
pub(crate) use font_traits::{apple_face, face_changed, face_with_traits, own_face_with_traits, symbolic_traits};
pub(crate) use fonts::{
    all_available_fonts, font_measures, is_custom_font_registered, is_stand_in, load_face_from_bytes,
    load_face_from_path, loaded_face_named, name_for_face, own_names, register_custom_font, stand_in_measures,
    stand_in_shape, stand_in_widths, unregister_custom_font, LetterShape, LoadedFace,
};
pub(crate) use labels::{look_bitmap, render_plain_text_page, rich_box};
pub use labels::{text_box, text_pictures, TextLook};
pub(crate) use layout::{lay_out, Heights, Laid, Line, Measured, Room};
pub(crate) use letter_widths::{
    has_even_digits, letter_of, line_share, plain_name, tells_slant, with_even_digits, with_line_share,
    with_told_slant, LetterWidths,
};
pub(crate) use letters::color_glyph;
pub(crate) use pieces::{Kind, Piece};
pub use string_drawing::register;
pub(crate) use styles::{Attached, Paragraph, Rich, Style};
pub(crate) use system_faces::{
    Design, SystemFace, Weight, Width, BOLD_TRAIT, CLASS_TRAITS, COMPOSITE_TRAIT, CONDENSED_TRAIT, EXPANDED_TRAIT,
    ITALIC_TRAIT, LOOSE_LINES_TRAIT, MONOSPACE_TRAIT, TIGHT_LINES_TRAIT,
};
pub(crate) use system_fonts::{system_loaded_face, weight_of, BOLD, REGULAR};

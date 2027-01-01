//! Turns text of any writing into placed glyphs, with help from the phone's other fonts.
//!
//! Used by `text::{fonts, layout, drawing}` and `core_text`. Uses `super::{fonts, system_fonts}`, `rustybuzz`,
//! `unicode_bidi` and `unicode_script`.
//!
//! Main parts, in order: submodules and what they offer to others.

mod breaks;
mod color_glyphs;
mod helping_fonts;
mod shaping;

pub(crate) use breaks::{line_breaks, Break};
pub(crate) use color_glyphs::{color_glyph, ColorGlyph};
pub(crate) use helping_fonts::{cjk_face, emoji_face};
pub(crate) use shaping::{directions, helping_face, shape, Glyph, Stretch, Wish};

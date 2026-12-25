//! The outlines of whole lines of text, for letters that are solid bodies.
//!
//! Used by `scene_kit::extrusions` through `super`. Uses `super::{font, font_metrics}`, `ttf_parser`,
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::counted`.
//!
//! Main part: `text_outlines`.

use ttf_parser::GlyphId;

use super::font::{build_font_state, resolve_font_state};
use super::font_metrics::{font_metrics_tuple, glyph_advance, glyph_for_character, PathOutlineBuilder};
use crate::apple::graphics::drawing::{new_path, path_lines};
use crate::apple::graphics::geometry::{self, Point, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The outlines of a text's letters, one list of figures for each, with the first line's base at 0, and how high its
/// lines are together. `size` is for a text without a font; lines longer than `wide` break between words.
pub(crate) fn text_outlines(font: Id, size: f64, text: &str, wide: Option<f64>) -> (Vec<Vec<Vec<Point>>>, f64) {
    let state =
        resolve_font_state(font).unwrap_or_else(|| build_font_state("Helvetica", size, IDENTITY, None, Vec::new()));
    let (ascent, descent, leading) = font_metrics_tuple(&state);
    let line_height = ascent + descent + leading;
    let glyphs = |text: &str| -> Vec<(u16, f64)> {
        text.chars()
            .map(|letter| glyph_for_character(&state, letter))
            .map(|glyph| (glyph, glyph_advance(&state, glyph)))
            .collect()
    };
    let width = |text: &str| glyphs(text).iter().map(|(_, advance)| advance).sum::<f64>();
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut current = String::new();
        for word in line.split_inclusive(' ') {
            let longer = format!("{current}{word}");
            if wide.is_some_and(|wide| !current.is_empty() && width(longer.trim_end()) > wide) {
                lines.push(std::mem::replace(&mut current, word.to_string()));
            } else {
                current = longer;
            }
        }
        lines.push(current);
    }
    let mut outlines = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        let base = -(row as f64) * line_height;
        let mut pen = 0.0;
        for (glyph, advance) in glyphs(line) {
            let path = new_path();
            if let Some(loaded) = &state.loaded {
                let mut builder = PathOutlineBuilder {
                    path,
                    scale: state.scale(),
                    transform: geometry::concat(
                        state.matrix,
                        Transform {
                            tx: pen,
                            ty: base,
                            ..IDENTITY
                        },
                    ),
                };
                loaded.face.outline_glyph(GlyphId(glyph), &mut builder);
            }
            let figures = path_lines(path);
            counted::release(path);
            if !figures.is_empty() {
                outlines.push(figures);
            }
            pen += advance;
        }
    }
    (outlines, lines.len() as f64 * line_height - descent - leading)
}

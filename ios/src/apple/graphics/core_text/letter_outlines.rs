//! The outlines of whole lines of text, for letters that are solid bodies.
//!
//! Used by `scene_kit::extrusions` through `super`. Uses `super::{font, font_metrics}`, `ttf_parser`,
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: `Setting`, breaking and cutting lines, `text_outlines`.

use ttf_parser::GlyphId;

use super::font::{build_font_state, resolve_font_state, FontState};
use super::font_metrics::{font_metrics_tuple, glyph_advance, glyph_for_character};
use super::kept_attributes::KeptAttributes;
use super::outline_builders::PathOutlineBuilder;
use crate::apple::graphics::drawing::{new_path, path_lines};
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Families that Apple sets with more room above their lines than the fonts themselves have.
const ROOMY_FAMILIES: [&str; 3] = ["helvetica", "times", "courier"];
const EXTRA_ROOM: f64 = 0.15;
const DOTS: char = '\u{2026}';

/// Where lines stand in a frame that is wide enough to break them.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Way {
    Left,
    Center,
    Right,
    Justified,
}

/// Which part of a line that is too long gives way to dots.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cut {
    Never,
    Start,
    Middle,
    End,
}

/// How a text is set: in a frame or from the left bottom on.
pub(crate) struct Setting {
    pub(crate) frame: Option<Rect>,
    /// Lines longer than the frame break between words.
    pub(crate) wraps: bool,
    pub(crate) way: Way,
    pub(crate) cut: Cut,
}

type Glyphs = Vec<(u16, f64)>;

fn glyphs(state: &FontState, text: &str) -> Glyphs {
    text.chars()
        .map(|letter| glyph_for_character(state, letter))
        .map(|glyph| (glyph, glyph_advance(state, glyph)))
        .collect()
}

fn width(state: &FontState, text: &str) -> f64 {
    glyphs(state, text).iter().map(|(_, advance)| advance).sum()
}

/// The lines of a text; the flag tells which of them go on in the next one.
fn broken(state: &FontState, text: &str, wide: Option<f64>) -> Vec<(String, bool)> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut current = String::new();
        for word in line.split_inclusive(' ') {
            let mut longer = format!("{current}{word}");
            let Some(wide) = wide else {
                current = longer;
                continue;
            };
            if !current.is_empty() && width(state, longer.trim_end()) > wide {
                lines.push((std::mem::take(&mut current), true));
                longer = word.to_string();
            }
            // A word that is longer than a line breaks anywhere.
            while longer.trim_end().chars().count() > 1 && width(state, longer.trim_end()) > wide {
                let mut fits = String::new();
                for letter in longer.chars() {
                    fits.push(letter);
                    if width(state, &fits) > wide && fits.chars().count() > 1 {
                        fits.pop();
                        break;
                    }
                }
                longer = longer[fits.len()..].to_string();
                lines.push((fits, true));
            }
            current = longer;
        }
        lines.push((current, false));
    }
    lines
}

/// A line that fits, with dots where something was taken out.
fn shortened(state: &FontState, line: &str, wide: f64, cut: Cut) -> String {
    if cut == Cut::Never || width(state, line) <= wide {
        return line.to_string();
    }
    let letters: Vec<char> = line.chars().collect();
    for kept in (0..letters.len()).rev() {
        let front = match cut {
            Cut::Start => 0,
            Cut::Middle => kept.div_ceil(2),
            _ => kept,
        };
        let mut text: String = letters[..front].iter().collect();
        text.push(DOTS);
        text.extend(&letters[letters.len() - (kept - front)..]);
        if width(state, &text) <= wide {
            return text;
        }
    }
    DOTS.to_string()
}

/// The outlines of a text's letters, one list of figures for each. Without a frame the last line stands at the bottom,
/// just above 0; in a frame the first one is at the top, and lines that find no room are left out. `size` is for a text
/// without a font.
pub(crate) fn text_outlines(font: Id, size: f64, text: &str, setting: &Setting) -> Vec<Vec<Vec<Point>>> {
    let state = resolve_font_state(font)
        .unwrap_or_else(|| build_font_state("Helvetica", size, IDENTITY, None, KeptAttributes::default()));
    let (ascent, descent, leading) = font_metrics_tuple(&state);
    let name = state.name.to_lowercase();
    let is_roomy = ROOMY_FAMILIES
        .iter()
        .any(|family| name.split('-').next() == Some(family));
    // Whole points, as Apple's lines have them.
    let extra = if is_roomy {
        ((ascent.round() + descent.round()) * EXTRA_ROOM + 0.5).floor()
    } else {
        leading.round()
    };
    let line_height = ascent.round() + descent.round() + extra;
    let wide = setting.frame.map(|frame| frame.size.width);
    let mut lines = broken(&state, text, wide.filter(|_| setting.wraps));
    let first = match setting.frame {
        Some(frame) => {
            if line_height > 0.0 {
                lines.truncate(((frame.size.height / line_height).floor() as usize).max(1));
            }
            frame.origin.y + frame.size.height - (ascent.round() + extra)
        }
        None => descent.ceil() + lines.len().saturating_sub(1) as f64 * line_height,
    };
    let mut outlines = Vec::new();
    for (row, (line, goes_on)) in lines.iter().enumerate() {
        let base = first - row as f64 * line_height;
        let line = match wide {
            Some(wide) => shortened(&state, line.trim_end(), wide, setting.cut),
            None => line.clone(),
        };
        let room = wide
            .filter(|_| setting.wraps)
            .map_or(0.0, |wide| wide - width(&state, &line));
        let spaces = line.matches(' ').count();
        let (start, more) = match setting.way {
            Way::Center => (room / 2.0, 0.0),
            Way::Right => (room, 0.0),
            Way::Justified if *goes_on && spaces > 0 => (0.0, room / spaces as f64),
            _ => (0.0, 0.0),
        };
        let mut pen = setting.frame.map_or(0.0, |frame| frame.origin.x) + start;
        for (letter, (glyph, advance)) in line.chars().zip(glyphs(&state, &line)) {
            let figures = letter_at(&state, glyph, pen, base);
            if !figures.is_empty() {
                outlines.push(figures);
            }
            pen += advance + if letter == ' ' { more } else { 0.0 };
        }
    }
    outlines
}

fn letter_at(state: &FontState, glyph: u16, x: f64, y: f64) -> Vec<Vec<Point>> {
    let path = new_path();
    if let Some(loaded) = &state.loaded {
        let place = Transform {
            tx: x,
            ty: y,
            ..IDENTITY
        };
        let mut builder = PathOutlineBuilder {
            path,
            scale: state.scale(),
            transform: geometry::concat(state.matrix, place),
            shape: state.shape,
        };
        loaded.face.outline_glyph(GlyphId(glyph), &mut builder);
    }
    let figures = path_lines(path);
    counted::release(path);
    figures
}

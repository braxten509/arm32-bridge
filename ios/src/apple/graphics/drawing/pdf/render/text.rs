//! The text operators of a PDF page.
//!
//! Used by `render`. Uses `fonts` for glyphs and the canvas to fill, stroke and clip them.
//!
//! Main parts, in order: `Settings` and `Matrices`, the operators, and showing a string.

use std::rc::Rc;

use super::fonts::{Font, Glyph, Segment, Shapes};
use super::values::Dictionary;
use super::{Painter, MOST_NESTING};
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::shapes::Outline;
use crate::apple::graphics::geometry::{self, Transform, IDENTITY};

/// How text is set; `q` and `Q` keep these.
#[derive(Clone)]
pub(super) struct Settings<'a> {
    character_spacing: f64,
    word_spacing: f64,
    /// The horizontal stretch, 1 for none.
    scale: f64,
    leading: f64,
    font: Option<Rc<Font<'a>>>,
    size: f64,
    /// The `Tr` rendering mode.
    mode: i32,
    rise: f64,
}

impl Default for Settings<'_> {
    fn default() -> Self {
        Self {
            character_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            font: None,
            size: 1.0,
            mode: 0,
            rise: 0.0,
        }
    }
}

/// Where the next glyph and the current line start.
#[derive(Clone, Copy)]
pub(super) struct Matrices {
    text: Transform,
    line: Transform,
}

impl Default for Matrices {
    fn default() -> Self {
        Self {
            text: IDENTITY,
            line: IDENTITY,
        }
    }
}

fn shifted(x: f64, y: f64) -> Transform {
    Transform {
        tx: x,
        ty: y,
        ..IDENTITY
    }
}

fn number_of(value: Option<&PdfValue>) -> f64 {
    match value {
        Some(PdfValue::Integer(number)) => *number as f64,
        Some(PdfValue::Real(number)) => *number,
        _ => 0.0,
    }
}

impl<'a> Painter<'a, '_> {
    pub(super) fn select_font(&mut self, value: &'a PdfValue, size: f64) {
        let key: *const PdfValue = value;
        let known = self.fonts.iter().find(|(seen, _)| *seen == key);
        let font = match known {
            Some((_, font)) => font.clone(),
            None => {
                let font = Rc::new(Font::read(self.book, value));
                self.fonts.push((key, font.clone()));
                font
            }
        };
        (self.state.text.font, self.state.text.size) = (Some(font), size);
    }

    fn next_line(&mut self, x: f64, y: f64) {
        self.matrices.line = geometry::concat(shifted(x, y), self.matrices.line);
        self.matrices.text = self.matrices.line;
    }

    pub(super) fn text_operator(&mut self, word: &str, operands: &[PdfValue], resources: &'a Dictionary) {
        let number = |place: usize| number_of(operands.get(place));
        match word {
            "BT" => self.matrices = Matrices::default(),
            "ET" => {
                if let Some(outline) = self.text_clip.take() {
                    self.canvas.clip_to(&outline, false);
                }
            }
            "Tc" => self.state.text.character_spacing = number(0),
            "Tw" => self.state.text.word_spacing = number(0),
            "Tz" => self.state.text.scale = number(0) / 100.0,
            "TL" => self.state.text.leading = number(0),
            "Tr" => self.state.text.mode = number(0) as i32,
            "Ts" => self.state.text.rise = number(0),
            "Tf" => {
                let book = self.book;
                let fonts = book.dictionary(book.get(resources, "Font"));
                if let Some(PdfValue::Name(name)) = operands.first() {
                    if let Some((_, value)) = fonts.iter().find(|(key, _)| key == name) {
                        self.select_font(value, number(1));
                    }
                }
            }
            "Td" => self.next_line(number(0), number(1)),
            "TD" => {
                self.state.text.leading = -number(1);
                self.next_line(number(0), number(1));
            }
            "T*" => self.next_line(0.0, -self.state.text.leading),
            "Tm" => {
                let [a, b, c, d, tx, ty] = [0, 1, 2, 3, 4, 5].map(number);
                self.matrices.line = Transform { a, b, c, d, tx, ty };
                self.matrices.text = self.matrices.line;
            }
            "Tj" => self.show_value(operands.first(), resources),
            "'" => {
                self.next_line(0.0, -self.state.text.leading);
                self.show_value(operands.first(), resources);
            }
            "\"" => {
                (self.state.text.word_spacing, self.state.text.character_spacing) = (number(0), number(1));
                self.next_line(0.0, -self.state.text.leading);
                self.show_value(operands.get(2), resources);
            }
            "TJ" => {
                let Some(PdfValue::Array(items)) = operands.first() else {
                    return;
                };
                for item in items {
                    match item {
                        PdfValue::String(_) => self.show_value(Some(item), resources),
                        // Thousandths of an em taken back from the pen.
                        adjustment => {
                            let settings = &self.state.text;
                            let back = -number_of(Some(adjustment)) / 1000.0 * settings.size;
                            let vertical = settings.font.as_ref().is_some_and(|font| font.vertical);
                            let step = match vertical {
                                true => shifted(0.0, back),
                                false => shifted(back * settings.scale, 0.0),
                            };
                            self.matrices.text = geometry::concat(step, self.matrices.text);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn show_value(&mut self, value: Option<&PdfValue>, resources: &'a Dictionary) {
        let Some(PdfValue::String(text)) = value else { return };
        let Some(font) = self.state.text.font.clone() else {
            return;
        };
        let mut place = 0;
        while place < text.len() && self.budget > 0 {
            self.budget -= 1;
            let (code, length) = font.next_code(&text[place..]);
            place += length;
            let (glyph, width) = font.glyph(code);
            let settings = self.state.text.clone();
            let (size, scale) = (settings.size, settings.scale);
            // From the glyph's ems to user space.
            let mut placed = Transform {
                a: size * scale,
                b: 0.0,
                c: 0.0,
                d: size,
                tx: 0.0,
                ty: settings.rise,
            };
            if font.vertical {
                // Vertical writing hangs each glyph centered below the pen.
                placed.tx -= width / 2.0 * size * scale;
                placed.ty -= 0.88 * size;
            }
            let user = geometry::concat(placed, self.matrices.text);
            match glyph {
                Glyph::Outline(segments) => self.glyph(&segments, user, resources),
                Glyph::Procedure(content) => self.procedure(&font, content, user, resources),
            }
            let word = if length == 1 && code == 32 {
                settings.word_spacing
            } else {
                0.0
            };
            let step = match font.vertical {
                true => shifted(0.0, -size + settings.character_spacing + word),
                false => shifted((width * size + settings.character_spacing + word) * scale, 0.0),
            };
            self.matrices.text = geometry::concat(step, self.matrices.text);
        }
    }

    fn glyph(&mut self, segments: &[Segment], user: Transform, resources: &'a Dictionary) {
        let mode = self.state.text.mode;
        if mode == 3 || segments.is_empty() {
            return;
        }
        let device = geometry::concat(user, self.canvas.state.ctm);
        let mut outline = Outline::default();
        let mut at = (0.0, 0.0);
        for &segment in segments {
            match segment.mapped(|(x, y)| geometry::apply(device, x, y)) {
                Segment::Move(to) => {
                    outline.move_to(to);
                    at = to;
                }
                Segment::Line(to) => {
                    outline.line_to(to);
                    at = to;
                }
                Segment::Curve(first, second, to) => {
                    outline.append_cubic_curve(first, second, to, &|point| point, Some(at));
                    at = to;
                }
                Segment::Close => outline.close(),
            }
        }
        // Modes 4 to 7 are 0 to 3 that also gather a clip.
        let paint = mode & 3;
        if paint == 0 || paint == 2 {
            self.fill_area(&outline, false, resources);
        }
        if paint == 1 || paint == 2 {
            self.stroke_area(&outline, resources);
        }
        if mode >= 4 {
            let clip = self.text_clip.get_or_insert_with(Outline::default);
            clip.append(&outline, &|point| point);
        }
    }

    /// A Type 3 glyph: its own content stream, drawn in its glyph space.
    fn procedure(&mut self, font: &Font<'a>, content: &'a PdfValue, user: Transform, resources: &'a Dictionary) {
        let Shapes::Procedures {
            resources: own, matrix, ..
        } = &font.shapes
        else {
            return;
        };
        let book = self.book;
        let Some((_, content)) = book.stream(content) else {
            return;
        };
        if self.depth >= MOST_NESTING || self.state.text.mode == 3 {
            return;
        }
        let resources = if own.is_empty() { resources } else { *own };
        let [a, b, c, d, tx, ty] = *matrix;
        self.save();
        let glyph = Transform { a, b, c, d, tx, ty };
        self.concatenate(geometry::concat(glyph, user));
        // `d1` glyphs are stencils in the text's color; their streams set none.
        let stencil = content.bytes.windows(3).any(|window| window == b" d1");
        let colorless = std::mem::replace(&mut self.colorless, stencil);
        if stencil {
            self.state.stroke = self.state.fill.clone();
        }
        let (path, matrices) = (std::mem::take(&mut self.path), self.matrices);
        self.depth += 1;
        self.run(&content.bytes, resources);
        self.depth -= 1;
        (self.path, self.matrices, self.colorless) = (path, matrices, colorless);
        self.restore();
    }
}

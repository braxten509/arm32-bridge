//! Paints laid out text: letters in their colors with outlines and shadows, picture letters, lines under and through.
//!
//! Used by `super::{labels, string_drawing, attribute_drawing}` and the layout manager's classes. Uses
//! `super::{fonts, layout, letters, pieces, styles}`, `drawing`'s `Canvas` and `shapes`.
//!
//! Main parts, in order: `Pen`, which draws glyphs into an outline, `Canvas::draw_laid`, its groups of letters painted
//! alike, picture letters, and lines under or through letters.

use std::sync::Arc;

use ttf_parser::{Face, GlyphId, OutlineBuilder};

use super::super::canvas_state::Shadow;
use super::super::{shapes, Bitmap, Canvas};
use super::fonts::{stand_in_shape, Font, LetterShape};
use super::layout::{Laid, Line};
use super::letters::{color_glyph, ColorGlyph};
use super::pieces::{Kind, Piece};
use super::styles::{Stroke, Style, TextShadow};
use crate::apple::graphics::geometry::{self, Rect, Transform};

/// Flattening granularity for glyph quadratic and cubic Bezier curves.
const CURVE_PIXELS_PER_STEP: f64 = 2.0;
const MAX_CURVE_STEPS: f64 = 16.0;
/// Large clip half-extent for unbounded rect sides during glyph clipping.
const OPEN_CLIP_EXTENT: f64 = 1e6;

// NSUnderlineStyle
const THICK: usize = 0x02;
const DOUBLE: usize = 0x08;
const PATTERNS: usize = 0x0F00;
const BY_WORD: usize = 0x8000;
/// Where a font without the numbers wants its lines, and how thick, as shares of the size.
const UNDERLINE_BELOW: f64 = 0.1;
const LINE_THICKNESS: f64 = 0.05;
const STRIKE_ABOVE: f64 = 0.25;

/// Glyph outlines into a device-space path: font units (y up) placed at a
/// pen position on a baseline in UIKit's flipped user space, then the CTM.
struct Pen<'a> {
    outline: &'a mut shapes::Outline,
    ctm: Transform,
    x: f64,
    baseline: f64,
    scale: f64,
    /// How much wider than tall letters are drawn, and how far their tops lean over.
    widening: f64,
    slant: f64,
    /// How much narrower or wider than the face's own the letters are.
    stretch: f64,
    last: (f64, f64),
}

impl Pen<'_> {
    fn map(&self, x: f32, y: f32) -> (f64, f64) {
        let (x, y) = (f64::from(x) * self.scale, f64::from(y) * self.scale);
        geometry::apply(
            self.ctm,
            self.x + (x * self.stretch + y * self.slant) * self.widening,
            self.baseline - y,
        )
    }

    /// Curves as short lines: about one per 2 device pixels of control polygon.
    fn curve(&mut self, points: &[(f64, f64)], at: impl Fn(f64) -> (f64, f64)) {
        let mut length = 0.0;
        let mut previous = self.last;
        for &point in points {
            length += ((point.0 - previous.0).powi(2) + (point.1 - previous.1).powi(2)).sqrt();
            previous = point;
        }
        let steps = (length / CURVE_PIXELS_PER_STEP).ceil().clamp(1.0, MAX_CURVE_STEPS) as usize;
        for i in 1..=steps {
            let point = at(i as f64 / steps as f64);
            self.outline.line_to(point);
        }
        self.last = *points.last().unwrap();
    }
}

impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.map(x, y);
        self.outline.move_to(self.last);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.map(x, y);
        self.outline.line_to(self.last);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (point0, point1, point2) = (self.last, self.map(x1, y1), self.map(x, y));
        self.curve(&[point1, point2], |progress| {
            let inverse = 1.0 - progress;
            (
                inverse * inverse * point0.0 + 2.0 * inverse * progress * point1.0 + progress * progress * point2.0,
                inverse * inverse * point0.1 + 2.0 * inverse * progress * point1.1 + progress * progress * point2.1,
            )
        });
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (point0, point1, point2, point3) = (self.last, self.map(x1, y1), self.map(x2, y2), self.map(x, y));
        self.curve(&[point1, point2, point3], |progress| {
            let inverse = 1.0 - progress;
            let (weight0, weight1, weight2, weight3) = (
                inverse * inverse * inverse,
                3.0 * inverse * inverse * progress,
                3.0 * inverse * progress * progress,
                progress * progress * progress,
            );
            (
                weight0 * point0.0 + weight1 * point1.0 + weight2 * point2.0 + weight3 * point3.0,
                weight0 * point0.1 + weight1 * point1.1 + weight2 * point2.1 + weight3 * point3.1,
            )
        });
    }

    fn close(&mut self) {
        self.outline.close();
    }
}

/// How a group of letters is painted.
#[derive(Clone, Copy, PartialEq)]
struct Paint {
    color: Option<[f64; 4]>,
    /// The outline's width in points (above 0: only the outline, below: filled too) and color.
    outline: (f64, Option<[f64; 4]>),
    shadow: Option<TextShadow>,
}

impl Paint {
    /// Lines under and through letters are filled, also where the letters are only outlined.
    fn of_line(style: &Style, stroke: Stroke) -> Paint {
        Paint {
            color: stroke.color.or(style.color),
            outline: (0.0, None),
            shadow: style.shadow,
        }
    }

    fn of(style: &Style) -> Paint {
        Paint {
            color: style.color,
            outline: (style.outline.0 * style.font.1, style.outline.1),
            shadow: style.shadow,
        }
    }
}

/// Letters, or lines, that are painted at once.
struct Group {
    paint: Paint,
    is_line: bool,
    outline: shapes::Outline,
}

/// The outline of the last group if it is painted this way, else of a new one.
fn group_for(groups: &mut Vec<Group>, paint: Paint, is_line: bool) -> &mut shapes::Outline {
    let same = groups
        .last()
        .is_some_and(|last| last.paint == paint && last.is_line == is_line);
    if !same {
        groups.push(Group {
            paint,
            is_line,
            outline: shapes::Outline::default(),
        });
    }
    let last = groups.len() - 1;
    &mut groups[last].outline
}

/// A picture in the text and the room it fills.
type Placed = (Rect, PlacedPicture, Paint);

enum PlacedPicture {
    Letter(Arc<ColorGlyph>),
    Attached(Arc<Bitmap>),
}

impl Canvas {
    /// Paints text whose top left corner is at `origin`, in UIKit's coordinates, inside `clip` if there is one.
    pub(in crate::apple::graphics) fn draw_laid(&mut self, laid: &Laid, origin: (f64, f64), clip: Option<Rect>) {
        for line in &laid.lines {
            self.fill_backgrounds(line, origin);
        }
        self.draw_letters(&laid.lines, origin, clip);
    }

    /// Paints lines of a text without what lies behind the letters.
    pub(in crate::apple::graphics) fn draw_letters(&mut self, lines: &[Line], origin: (f64, f64), clip: Option<Rect>) {
        let mode = self.state.text_mode;
        // CGTextDrawingMode: fill, stroke, fill+stroke, invisible, then the same four adding to the clip.
        let clips = (4..=7).contains(&mode);
        if mode & 3 == 3 && !clips {
            return;
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut pictures: Vec<Placed> = Vec::new();
        for line in lines {
            for piece in &line.pieces {
                self.trace(piece, line, origin, &mut groups, &mut pictures);
            }
        }
        for group in &groups {
            self.paint_group(group, clip);
        }
        for (rect, picture, paint) in &pictures {
            self.paint_picture(*rect, picture, paint);
        }
        if clips {
            let mut whole = shapes::Outline::default();
            for group in &groups {
                whole.append(&group.outline, &|point| point);
            }
            self.clip_to(&whole, false);
        }
    }

    pub(in crate::apple::graphics) fn fill_backgrounds(&mut self, line: &Line, origin: (f64, f64)) {
        for piece in &line.pieces {
            if let Some(color) = piece.style.background {
                let left = origin.0 + piece.left;
                let rect = Rect::new(left, origin.1 + line.top, piece.width, line.height);
                self.with_fill(color, |surface| surface.fill_rect(rect));
            }
        }
    }

    fn with_fill(&mut self, color: [f64; 4], paint: impl FnOnce(&mut Canvas)) {
        let own = std::mem::replace(&mut self.state.fill, color);
        paint(self);
        self.state.fill = own;
    }

    /// Adds a piece's letters and lines to the groups, in device pixels, and its pictures to their list.
    fn trace(
        &self,
        piece: &Piece,
        line: &Line,
        origin: (f64, f64),
        groups: &mut Vec<Group>,
        pictures: &mut Vec<Placed>,
    ) {
        let style = &piece.style;
        let baseline = origin.1 + line.baseline - style.lift;
        let left = origin.0 + piece.left;
        let paint = Paint::of(style);
        self.trace_line(piece, false, (left, baseline), groups);
        if let (Kind::Picture, Some(attached)) = (piece.kind, &style.picture) {
            let (width, height) = attached.size;
            let rect = Rect::new(left, baseline - attached.bottom - height, width, height);
            let bitmap = attached.bitmap.clone();
            pictures.extend(bitmap.map(|bitmap| (rect, PlacedPicture::Attached(bitmap), paint)));
            return;
        }
        if let (Kind::Letters | Kind::Dots, Some(loaded)) = (piece.kind, piece.stretch.loaded) {
            let size = piece.stretch.size;
            let widening = style.widening.exp();
            // Letters another font helps out with stay as that font has them.
            let shape = if piece.stretch.own {
                stand_in_shape(&style.font.0, loaded)
            } else {
                LetterShape::PLAIN
            };
            let mut pen = Pen {
                outline: group_for(groups, paint, false),
                ctm: self.state.ctm,
                x: left,
                baseline,
                scale: size / f64::from(loaded.face.units_per_em().max(1)),
                widening,
                slant: style.slant + shape.lean,
                stretch: shape.stretch,
                last: (0.0, 0.0),
            };
            let mut x = left;
            for glyph in &piece.stretch.glyphs {
                pen.x = x + glyph.right * widening;
                pen.baseline = baseline - glyph.up;
                match color_glyph(loaded, glyph.id) {
                    Some(picture) => {
                        let (width, height) = (picture.width * size, picture.height * size);
                        let top = pen.baseline - (picture.bottom * size + height);
                        let rect = Rect::new(pen.x + picture.left * size, top, width, height);
                        pictures.push((rect, PlacedPicture::Letter(picture), paint));
                    }
                    None => {
                        loaded.face.outline_glyph(GlyphId(glyph.id), &mut pen);
                    }
                }
                x += glyph.advance * widening;
            }
        }
        self.trace_line(piece, true, (left, baseline), groups);
    }

    /// Adds the line under a piece, or the one through it.
    fn trace_line(&self, piece: &Piece, strike: bool, place: (f64, f64), groups: &mut Vec<Group>) {
        let style = &piece.style;
        let stroke = if strike { style.strike } else { style.underline };
        if stroke.style != 0 {
            let outline = group_for(groups, Paint::of_line(style, stroke), true);
            for rect in line_rects(piece, strike, place) {
                outline.rect(rect, &self.to_device());
            }
        }
    }

    fn paint_group(&mut self, group: &Group, clip: Option<Rect>) {
        let (paint, outline) = (&group.paint, &group.outline);
        if outline.is_empty() {
            return;
        }
        let (mut fill, mut stroke) = match self.state.text_mode & 3 {
            0 => (true, false),
            1 => (false, true),
            2 => (true, true),
            _ => return,
        };
        let own = self.state.clone();
        if paint.outline.0 != 0.0 {
            (fill, stroke) = (paint.outline.0 < 0.0, true);
            self.state.line_width = paint.outline.0.abs();
            self.state.stroke = paint.outline.1.or(paint.color).unwrap_or(self.state.fill);
        }
        self.state.fill = paint.color.unwrap_or(self.state.fill);
        self.set_text_shadow(paint);
        // Painted only inside the rect; the letters mostly don't reach its edges, and then need no clip.
        let clip = clip.map(open_clip).filter(|rect| {
            let (inside, letters) = (self.rect_area(*rect), self.outline_area(outline, stroke));
            letters.x0 < inside.x0 || letters.y0 < inside.y0 || letters.x1 > inside.x1 || letters.y1 > inside.y1
        });
        // The glyphs move with a shadow's surface (`by`); its CTM already has.
        self.shadowed(
            |surface| surface.outline_area(outline, stroke),
            |surface, by| {
                let saved = surface.state.clip.clone();
                if let Some(rect) = clip {
                    let mut bounds = shapes::Outline::default();
                    let ctm = surface.state.ctm;
                    bounds.rect(rect, &|(x, y)| geometry::apply(ctm, x, y));
                    surface.clip_to(&bounds, false);
                }
                let glyphs = outline.moved(by);
                if fill {
                    surface.fill_outline(&glyphs, false);
                }
                if stroke {
                    surface.stroke_outline(&glyphs);
                }
                surface.state.clip = saved;
            },
        );
        self.state = own;
    }

    /// Paints a letter that is a picture; `matrix` leads from its place, in shares of the font size, to the pixels.
    pub(in crate::apple::graphics) fn paint_color_glyph(&mut self, letter: &ColorGlyph, matrix: Transform) {
        let own = self.state.clone();
        self.state.ctm = matrix;
        self.state.alpha *= self.state.fill[3];
        let rect = Rect::new(letter.left, letter.bottom, letter.width, letter.height);
        let picture = letter.picture_for(letter.height * (matrix.a * matrix.d - matrix.b * matrix.c).abs().sqrt());
        self.shadowed(
            |surface| surface.rect_area(rect),
            |surface, _| surface.draw_bitmap(rect, picture, &|across, down| (across, down)),
        );
        self.state = own;
    }

    fn set_text_shadow(&mut self, paint: &Paint) {
        if let Some(shadow) = paint.shadow {
            let ctm = self.state.ctm;
            let scale = (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt();
            self.state.shadow = Some(Shadow {
                offset: (shadow.offset.0 * scale, -shadow.offset.1 * scale),
                blur: shadow.blur * scale,
                color: shadow.color,
            });
        }
    }

    fn paint_picture(&mut self, rect: Rect, picture: &PlacedPicture, paint: &Paint) {
        let own = self.state.clone();
        let ctm = self.state.ctm;
        let picture = match picture {
            PlacedPicture::Attached(bitmap) => bitmap,
            PlacedPicture::Letter(letter) => {
                // Picture letters fade with their color.
                self.state.alpha *= paint.color.unwrap_or(self.state.fill)[3];
                letter.picture_for(rect.size.height * (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt())
            }
        };
        self.set_text_shadow(paint);
        self.shadowed(
            |surface| surface.rect_area(rect),
            |surface, _| surface.draw_bitmap(rect, picture, &|across, down| (across, 1.0 - down)),
        );
        self.state = own;
    }
}

/// A rect whose endless sides are far away.
fn open_clip(rect: Rect) -> Rect {
    let open = |start: f64, length: f64| {
        if length.is_finite() {
            (start, length)
        } else {
            (start - OPEN_CLIP_EXTENT, 2.0 * OPEN_CLIP_EXTENT)
        }
    };
    let (x, width) = open(rect.origin.x, rect.size.width);
    let (y, height) = open(rect.origin.y, rect.size.height);
    Rect::new(x, y, width, height)
}

/// The rects of the line under a piece whose letters stand at `place`, or of the one through it.
fn line_rects(piece: &Piece, strike: bool, place: (f64, f64)) -> Vec<Rect> {
    let style = &piece.style;
    let stroke = if strike { style.strike } else { style.underline };
    let font = Font::named(&style.font.0, style.font.1);
    let measured = |face: &'static Face<'static>| {
        let metrics = if strike {
            face.strikeout_metrics()
        } else {
            face.underline_metrics()
        }?;
        let scale = font.size / f64::from(face.units_per_em().max(1));
        Some((
            f64::from(metrics.position) * scale,
            f64::from(metrics.thickness) * scale,
        ))
    };
    let usual = if strike { STRIKE_ABOVE } else { -UNDERLINE_BELOW };
    let measures = font.face().and_then(measured);
    let (position, thickness) = measures.unwrap_or((usual * font.size, LINE_THICKNESS * font.size));
    let thickness = if stroke.style & THICK != 0 {
        thickness * 2.0
    } else {
        thickness
    };
    let lines = if stroke.style & DOUBLE != 0 { 2 } else { 1 };
    let mut rects = Vec::new();
    for (start, length) in stroked_parts(piece, stroke.style, thickness) {
        for line in 0..lines {
            let top = place.1 - position - thickness / 2.0 + f64::from(line) * 2.0 * thickness;
            rects.push(Rect::new(place.0 + start, top, length, thickness));
        }
    }
    rects
}

/// Where along a piece its line goes, as start and length: all of it, only under words, or in dots and dashes.
fn stroked_parts(piece: &Piece, style: usize, thickness: f64) -> Vec<(f64, f64)> {
    let parts = if style & BY_WORD != 0 {
        words(piece)
    } else {
        vec![(0.0, piece.width)]
    };
    let unit = 3.0 * thickness;
    let dashes: &[f64] = match style & PATTERNS {
        0x100 => &[1.0, 1.0],
        0x200 => &[3.0, 1.0],
        0x300 => &[3.0, 1.0, 1.0, 1.0],
        0x400 => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => return parts,
    };
    if unit <= 0.0 {
        return parts;
    }
    let mut dashed = Vec::new();
    for (start, length) in parts {
        let (mut at, mut next) = (0.0, 0);
        while at < length {
            let dash = dashes[next % dashes.len()] * unit;
            if next % 2 == 0 {
                dashed.push((start + at, dash.min(length - at)));
            }
            at += dash;
            next += 1;
        }
    }
    dashed
}

/// The parts of a piece between its spaces.
fn words(piece: &Piece) -> Vec<(f64, f64)> {
    let space = piece.stretch.loaded.and_then(|loaded| loaded.face.glyph_index(' '));
    let widening = piece.style.widening.exp();
    let mut words: Vec<(f64, f64)> = Vec::new();
    let (mut at, mut goes_on) = (0.0, false);
    for glyph in &piece.stretch.glyphs {
        let wide = glyph.advance * widening;
        let is_space = piece.kind == Kind::Tab || space.is_some_and(|space| space.0 == glyph.id);
        match words.last_mut().filter(|_| goes_on && !is_space) {
            Some(word) => word.1 += wide,
            None if !is_space => words.push((at, wide)),
            None => {}
        }
        goes_on = !is_space;
        at += wide;
    }
    words
}

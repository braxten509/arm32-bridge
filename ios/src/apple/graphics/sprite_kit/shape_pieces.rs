//! The pieces of an `SKShapeNode`.
//!
//! Those are one picture, or its inside and its line apart when a game's shader, a texture or a glow is on one of them.
//!
//! Used by `super::pieces`. Uses `super::{node_pictures, piece_makers, shading, state, texture}`,
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::properties`.
//!
//! Main parts, in order: `add_shape`, its inside, and lines with a shader or a texture.

use super::node_pictures::{shape_picture, shape_room, ShapePart};
use super::piece_makers::{part_of, shade_on, tint_of};
use super::pieces::{add_picture, Item, Piece, Quad, Source};
use super::shading::{Edge, Shade};
use super::state::{ShapeState, TextureState};
use super::texture::texture_state;
use super::FILTERING_NEAREST;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{self, Point, Transform};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

pub(super) fn add_shape(pieces: &mut Vec<Piece>, shape: &ShapeState, item: &Item, scale: f64) {
    let set = |key| property_get(item.node, key).unwrap_or(0) as Id;
    let (inside_shader, line_shader) = (set("fillShader"), set("strokeShader"));
    let plain_inside = inside_shader == 0 && shape.fill_texture == 0;
    let plain_line = line_shader == 0 && shape.stroke_texture == 0;
    let picture = |part| shape_picture((item.node, part), shape, item.to_pixel, scale);
    if plain_inside && plain_line && shape.glow_width <= 0.0 {
        return add_picture(pieces, picture(ShapePart::Whole), shape.blend_mode, item);
    }
    if shape.fill_color[3] > 0.0 {
        add_picture(pieces, picture(ShapePart::Inside), shape.blend_mode, item);
        if let Some(Piece::Quad(quad)) = pieces.last_mut().filter(|_| !plain_inside) {
            change_inside(quad, shape, item, inside_shader);
        }
    }
    if shape.stroke_color[3] <= 0.0 {
        return;
    }
    if plain_line || !add_line(pieces, shape, item, line_shader) {
        add_picture(pieces, picture(ShapePart::Line), shape.blend_mode, item);
    }
}

/// Gives the inside just added its texture's tint and its shader.
fn change_inside(quad: &mut Quad, shape: &ShapeState, item: &Item, shader: Id) {
    let textured = texture_state(shape.fill_texture).is_some_and(|texture| texture.bitmap.is_some());
    if textured {
        quad.tint = tint_of(shape.fill_color, 1.0, item.alpha);
    }
    let attributes = property_get(item.node, "attributeValues").unwrap_or(0) as Id;
    quad.shade = shade_on(&quad.place, shader, attributes, Edge::Picture);
    if let Some(shade) = &mut quad.shade {
        let room = shape_room(0.0, 0.0) * item.to_pixel.a.hypot(item.to_pixel.b);
        let [_, kept, width, height] = &mut shade.values[0];
        *kept = room as f32;
        (*width, *height) = (*width - 2.0 * *kept, *height - 2.0 * *kept);
    }
}

/// The shortest copy of a texture along a line, in points, and the most copies along one.
const LEAST_COPY: f64 = 0.5;
const MOST_COPIES: f64 = 4096.0;

/// What a line is colored with.
enum LineLook {
    Shader(Shade),
    /// A texture, and how long each of its copies along the line is.
    Texture(TextureState, f64),
}

/// Adds a line as boxes, one after the other; `false` when it has nothing special to show.
fn add_line(pieces: &mut Vec<Piece>, shape: &ShapeState, item: &Item, shader: Id) -> bool {
    let lines = drawing::path_lines(shape.path);
    let length: f64 = lines.iter().flat_map(|line| line.windows(2)).map(length_of).sum();
    if shape.line_width <= 0.0 || length <= 0.0 {
        return false;
    }
    let attributes = property_get(item.node, "attributeValues").unwrap_or(0) as Id;
    let look = if let Some(mut shade) = shade_on(&item.to_pixel, shader, attributes, Edge::Line) {
        shade.values[0][1] = length as f32;
        LineLook::Shader(shade)
    } else if let Some(texture) = texture_state(shape.stroke_texture).filter(|texture| texture.bitmap.is_some()) {
        let natural = shape.line_width * texture.size.width / texture.size.height.max(f64::MIN_POSITIVE);
        // A texture that is hardly wide at all would need no end of copies.
        let copies = (length / natural.max(LEAST_COPY)).floor().clamp(1.0, MOST_COPIES);
        LineLook::Texture(texture, length / copies)
    } else {
        return false;
    };
    let mut done = 0.0;
    for line in &lines {
        for (index, pair) in line.windows(2).enumerate() {
            let own_length = length_of(pair);
            if own_length <= 0.0 {
                continue;
            }
            let more = closing_room(line, index, shape.line_width);
            let stretch = Stretch {
                from: pair[0],
                along: (
                    (pair[1].x - pair[0].x) / own_length,
                    (pair[1].y - pair[0].y) / own_length,
                ),
                ends: (-more, own_length + more),
                done,
            };
            stretch.add(pieces, shape, item, &look);
            done += own_length;
        }
    }
    true
}

fn length_of(pair: &[Point]) -> f64 {
    (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y)
}

/// How much longer a stretch must be to leave no gap where the line bends after it.
fn closing_room(line: &[Point], index: usize, width: f64) -> f64 {
    let way = |at: usize| (line[at + 1].y - line[at].y).atan2(line[at + 1].x - line[at].x);
    if index + 2 >= line.len() {
        return 0.0;
    }
    let turn = (way(index + 1) - way(index)).sin().abs();
    (width * 0.25 * turn).min(width * 0.5)
}

/// A straight stretch of a line, `done` points after its start.
struct Stretch {
    from: Point,
    along: (f64, f64),
    ends: (f64, f64),
    done: f64,
}

impl Stretch {
    fn add(&self, pieces: &mut Vec<Piece>, shape: &ShapeState, item: &Item, look: &LineLook) {
        let tint = tint_of(shape.stroke_color, 1.0, item.alpha);
        let (start, end) = self.ends;
        let (texture, copy) = match look {
            LineLook::Shader(shade) => {
                let quad = Quad {
                    place: self.place(shape.line_width, (start, end), item),
                    source: Source::Plain,
                    part: [self.done + start, 0.0, self.done + end, 1.0],
                    tint,
                    nearest: false,
                    blend_mode: shape.blend_mode,
                    shade: Some(shade.clone()),
                };
                return pieces.push(Piece::Quad(quad));
            }
            LineLook::Texture(texture, copy) => (texture, *copy),
        };
        let Some(bitmap) = &texture.bitmap else { return };
        let first = ((self.done + start) / copy).floor() as isize;
        let last = ((self.done + end) / copy).ceil() as isize;
        for number in first..last {
            let begins = number as f64 * copy - self.done;
            let (left, right) = (begins.max(start), (begins + copy).min(end));
            if right <= left {
                continue;
            }
            let shares = ((left - begins) / copy, (right - begins) / copy);
            pieces.push(Piece::Quad(Quad {
                place: self.place(shape.line_width, (left, right), item),
                source: Source::Picture(bitmap.clone()),
                part: part_of(texture, (shares.0, 0.0, shares.1, 1.0)),
                tint,
                nearest: texture.filtering_mode == FILTERING_NEAREST,
                blend_mode: shape.blend_mode,
                shade: None,
            }));
        }
    }

    /// Where the unit square lands: its side to the right along the line, its top on the line's left.
    fn place(&self, width: f64, (left, right): (f64, f64), item: &Item) -> Transform {
        let (across, up) = self.along;
        let square = Transform {
            a: across * (right - left),
            b: up * (right - left),
            c: -up * width,
            d: across * width,
            tx: self.from.x + across * left + up * width * 0.5,
            ty: self.from.y + up * left - across * width * 0.5,
        };
        geometry::concat(square, item.to_pixel)
    }
}

//! A scene as a list of flat pieces in the order they are drawn: sprites, shapes, labels, and particles.
//!
//! Used by `super::render`, which paints the pieces on the processor, and by `super::chip`, which has the
//! graphics chip draw them. Uses `super::{extra_nodes, node_pictures, node_query, scene, state, texture}`
//! and `crate::apple::graphics::{drawing, geometry}`.
//!
//! Main parts, in order: `Quad` and `Piece`, `scene_pieces` and `node_pieces`, the walk through the nodes,
//! sprites with their stretched middles, and particles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::extra_nodes::crop_mask_node;
use super::node_pictures::{label_picture, shape_picture, NodePicture};
use super::node_query::local_transform;
use super::scene::scene_to_view_transform;
use super::state::{EmitterState, SpriteState, TextureState, EMITTERS, LABELS, NODES, SHAPES, SPRITES};
use super::texture::texture_state;
use super::{BLEND_MODE_ALPHA, FILTERING_NEAREST};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{self, Rect, Size, Transform};
use crate::apple_objects::runtime::Id;

const MAX_DEPTH: usize = 128;
/// A middle this close to the whole picture is not stretched on its own.
const WHOLE_TOLERANCE: f64 = 1e-6;

/// What a quad shows.
#[derive(Clone)]
pub(super) enum Source {
    Picture(Arc<Bitmap>),
    Plain,
    /// A soft round dot, as particles without a texture are.
    Dot,
}

/// One square on the screen.
pub(super) struct Quad {
    /// Where the unit square lands, in pixels counted from the top left.
    pub(super) place: Transform,
    pub(super) source: Source,
    /// Where in the picture the unit square's origin and far corner are, from 0 to 1, with 0 at the top.
    pub(super) part: [f64; 4],
    /// The color mixed in; its alpha is the strength of the whole quad.
    pub(super) tint: [f32; 4],
    /// How much of the picture's own color gives way to the tint.
    pub(super) factor: f32,
    pub(super) nearest: bool,
    pub(super) blend_mode: isize,
}

impl Quad {
    /// The left, top, right, and bottom of the quad, in pixels.
    pub(super) fn pixel_box(&self) -> (f64, f64, f64, f64) {
        let place = &self.place;
        let corners = [
            (place.tx, place.ty),
            (place.tx + place.a, place.ty + place.b),
            (place.tx + place.c, place.ty + place.d),
            (place.tx + place.a + place.c, place.ty + place.b + place.d),
        ];
        let start = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        corners.iter().fold(start, |(left, top, right, bottom), &(x, y)| {
            (left.min(x), top.min(y), right.max(x), bottom.max(y))
        })
    }
}

pub(super) enum Piece {
    Quad(Quad),
    /// The content shows only where the mask is opaque.
    Cropped {
        content: Vec<Piece>,
        mask: Vec<Piece>,
    },
}

/// Everything `scene` shows in a view of `view_size`, drawn `width` by `height` pixels large.
pub(super) fn scene_pieces(scene: Id, view_size: Size, (width, height): (usize, usize), scale: f64) -> Vec<Piece> {
    let view_to_pixel = Transform {
        a: width as f64 / view_size.width.max(1.0),
        b: 0.0,
        c: 0.0,
        d: height as f64 / view_size.height.max(1.0),
        tx: 0.0,
        ty: 0.0,
    };
    let to_pixel = geometry::concat(scene_to_view_transform(scene, view_size), view_to_pixel);
    let mut items = Vec::new();
    collect(scene, to_pixel, 1.0, 0.0, true, &mut items, 0);
    pieces_of(items, scale)
}

/// Everything `node` shows, itself included, where `to_pixel` takes its parent's points.
pub(super) fn node_pieces(node: Id, to_pixel: Transform, scale: f64) -> Vec<Piece> {
    let mut items = Vec::new();
    collect(node, to_pixel, 1.0, 0.0, false, &mut items, 0);
    pieces_of(items, scale)
}

struct Item {
    node: Id,
    to_pixel: Transform,
    alpha: f64,
    z_position: f64,
    own_scale: (f64, f64),
    mask: Id,
    depth: usize,
}

fn collect(
    node: Id,
    parent_to_pixel: Transform,
    parent_alpha: f64,
    parent_z: f64,
    is_scene_root: bool,
    items: &mut Vec<Item>,
    depth: usize,
) {
    if node == 0 || depth >= MAX_DEPTH {
        return;
    }
    let seen = read(&NODES, node, |state| {
        (!state.hidden && state.alpha > 0.0).then(|| {
            (
                local_transform(state),
                state.alpha,
                state.z_position,
                (state.x_scale, state.y_scale),
                state.children.clone(),
            )
        })
    });
    let Some(Some((local, own_alpha, own_z, own_scale, children))) = seen else {
        return;
    };
    let to_pixel = if is_scene_root {
        parent_to_pixel
    } else {
        geometry::concat(local, parent_to_pixel)
    };
    let alpha = (parent_alpha * own_alpha).clamp(0.0, 1.0);
    let z_position = parent_z + own_z;
    let mask = Some(crop_mask_node(node)).filter(|&mask| mask != node).unwrap_or(0);
    items.push(Item {
        node,
        to_pixel,
        alpha,
        z_position,
        own_scale,
        mask,
        depth,
    });
    if mask == 0 {
        for child in children {
            collect(child, to_pixel, alpha, z_position, false, items, depth + 1);
        }
    }
}

/// The items from back to front; those at the same height stay in the order of the tree.
fn pieces_of(mut items: Vec<Item>, scale: f64) -> Vec<Piece> {
    items.sort_by(|left, right| left.z_position.total_cmp(&right.z_position));
    let mut pieces = Vec::with_capacity(items.len());
    for item in &items {
        if item.mask != 0 {
            pieces.push(cropped(item, scale));
        } else if let Some(sprite) = read(&SPRITES, item.node, Clone::clone) {
            add_sprite(&mut pieces, &sprite, item);
        } else if let Some(shape) = read(&SHAPES, item.node, Clone::clone) {
            let picture = shape_picture(item.node, &shape, item.to_pixel, scale);
            add_picture(&mut pieces, picture, shape.blend_mode, item);
        } else if let Some(label) = read(&LABELS, item.node, Clone::clone) {
            let picture = label_picture(item.node, &label, scale);
            add_picture(&mut pieces, picture, label.blend_mode, item);
        } else if let Some(texture) = read(&EMITTERS, item.node, |emitter| emitter.particle_texture) {
            let texture = texture_state(texture);
            read(&EMITTERS, item.node, |emitter| {
                add_particles(&mut pieces, emitter, texture.as_ref(), item);
            });
        }
    }
    pieces
}

/// Reads `node`'s row in `table`, if it has one.
fn read<Row, Answer>(
    table: &Mutex<Option<HashMap<Id, Row>>>,
    node: Id,
    ask: impl FnOnce(&Row) -> Answer,
) -> Option<Answer> {
    let table = table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.as_ref().and_then(|rows| rows.get(&node)).map(ask)
}

fn cropped(item: &Item, scale: f64) -> Piece {
    let children = read(&NODES, item.node, |state| state.children.clone()).unwrap_or_default();
    let mut content = Vec::new();
    for child in children {
        collect(
            child,
            item.to_pixel,
            item.alpha,
            0.0,
            false,
            &mut content,
            item.depth + 1,
        );
    }
    let mut mask = Vec::new();
    collect(item.mask, item.to_pixel, 1.0, 0.0, false, &mut mask, item.depth + 1);
    Piece::Cropped {
        content: pieces_of(content, scale),
        mask: pieces_of(mask, scale),
    }
}

/// Where the unit square lands when `rect` is what it stands for.
fn place_of(rect: Rect, to_pixel: Transform) -> Transform {
    let square = Transform {
        a: rect.size.width,
        b: 0.0,
        c: 0.0,
        d: rect.size.height,
        tx: rect.origin.x,
        ty: rect.origin.y,
    };
    geometry::concat(square, to_pixel)
}

fn add_picture(pieces: &mut Vec<Piece>, picture: Option<NodePicture>, blend_mode: isize, item: &Item) {
    if let Some(picture) = picture {
        pieces.push(Piece::Quad(Quad {
            place: place_of(picture.rect, item.to_pixel),
            source: Source::Picture(picture.bitmap),
            part: picture.part,
            tint: [0.0, 0.0, 0.0, item.alpha as f32],
            factor: 0.0,
            nearest: false,
            blend_mode,
        }));
    }
}

// ----- Sprites -----

fn add_sprite(pieces: &mut Vec<Piece>, sprite: &SpriteState, item: &Item) {
    let (width, height) = (sprite.size.width, sprite.size.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let left = -width * sprite.anchor_point.x;
    let bottom = -height * sprite.anchor_point.y;
    let [red, green, blue, strength] = sprite.color.map(|channel| channel as f32);
    let texture = texture_state(sprite.texture);
    let shown = texture
        .as_ref()
        .and_then(|state| state.bitmap.as_ref().map(|bitmap| (state, bitmap)));
    let Some((texture, bitmap)) = shown else {
        pieces.push(Piece::Quad(Quad {
            place: place_of(Rect::new(left, bottom, width, height), item.to_pixel),
            source: Source::Plain,
            part: [0.0, 1.0, 1.0, 0.0],
            tint: [red, green, blue, strength * item.alpha as f32],
            factor: 1.0,
            nearest: false,
            blend_mode: sprite.blend_mode,
        }));
        return;
    };
    let center = sprite.center_rect;
    let (own_wide, own_high) = item.own_scale;
    let columns = bands(
        width,
        (center.origin.x, center.size.width),
        texture.size.width / own_wide.abs().max(f64::MIN_POSITIVE),
    );
    let rows = bands(
        height,
        (center.origin.y, center.size.height),
        texture.size.height / own_high.abs().max(f64::MIN_POSITIVE),
    );
    for row in &rows {
        for column in &columns {
            let rect = Rect::new(
                left + column.from,
                bottom + row.from,
                column.to - column.from,
                row.to - row.from,
            );
            pieces.push(Piece::Quad(Quad {
                place: place_of(rect, item.to_pixel),
                source: Source::Picture(bitmap.clone()),
                part: part_of(texture, (column.first, row.first, column.last, row.last)),
                tint: [red, green, blue, item.alpha as f32],
                factor: sprite.color_blend_factor.clamp(0.0, 1.0) as f32,
                nearest: texture.filtering_mode == FILTERING_NEAREST,
                blend_mode: sprite.blend_mode,
            }));
        }
    }
}

/// The part of a texture's bitmap between two of its own points, which count from the bottom.
fn part_of(texture: &TextureState, (left, bottom, right, top): (f64, f64, f64, f64)) -> [f64; 4] {
    let own = texture.texture_rect;
    [
        own.origin.x + left * own.size.width,
        1.0 - (own.origin.y + bottom * own.size.height),
        own.origin.x + right * own.size.width,
        1.0 - (own.origin.y + top * own.size.height),
    ]
}

/// A stretch of a sprite and the stretch of its texture shown there.
struct Band {
    from: f64,
    to: f64,
    first: f64,
    last: f64,
}

/// Cuts one side of a sprite into edge, middle, and edge, where only the middle stretches.
fn bands(length: f64, (start, size): (f64, f64), natural: f64) -> Vec<Band> {
    let whole = vec![Band {
        from: 0.0,
        to: length,
        first: 0.0,
        last: 1.0,
    }];
    let end = start + size;
    let is_whole = start <= WHOLE_TOLERANCE && end >= 1.0 - WHOLE_TOLERANCE;
    if is_whole || !(0.0..=1.0).contains(&start) || !(start..=1.0).contains(&end) || !natural.is_finite() {
        return whole;
    }
    let (mut before, mut after) = (start * natural, (1.0 - end) * natural);
    let edges = before + after;
    if edges > length {
        (before, after) = (before / edges * length, after / edges * length);
    }
    let stops = [(0.0, 0.0), (before, start), (length - after, end), (length, 1.0)];
    stops
        .windows(2)
        .filter(|pair| pair[1].0 > pair[0].0)
        .map(|pair| Band {
            from: pair[0].0,
            to: pair[1].0,
            first: pair[0].1,
            last: pair[1].1,
        })
        .collect()
}

// ----- Particles -----

fn add_particles(pieces: &mut Vec<Piece>, emitter: &EmitterState, texture: Option<&TextureState>, item: &Item) {
    let shown = texture.and_then(|state| state.bitmap.as_ref().map(|bitmap| (state, bitmap)));
    let factor = emitter.particle_color_blend_factor.clamp(0.0, 1.0) as f32;
    for particle in &emitter.particles {
        let width = emitter.particle_size.width * particle.scale;
        let height = emitter.particle_size.height * particle.scale;
        let strength = (item.alpha * particle.alpha) as f32;
        if width <= 0.0 || height <= 0.0 || strength <= 0.0 {
            continue;
        }
        let (sine, cosine) = particle.rotation.sin_cos();
        let turned = Transform {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            tx: particle.x,
            ty: particle.y,
        };
        let rect = Rect::new(-width * 0.5, -height * 0.5, width, height);
        let [red, green, blue, alpha] = particle.color.map(|channel| channel as f32);
        let (source, part, alpha) = match shown {
            Some((texture, bitmap)) => (
                Source::Picture(bitmap.clone()),
                part_of(texture, (0.0, 0.0, 1.0, 1.0)),
                1.0,
            ),
            None => (Source::Dot, [0.0, 1.0, 1.0, 0.0], alpha),
        };
        pieces.push(Piece::Quad(Quad {
            place: place_of(rect, geometry::concat(turned, item.to_pixel)),
            source,
            part,
            tint: [red, green, blue, alpha * strength],
            factor,
            nearest: false,
            blend_mode: emitter.particle_blend_mode,
        }));
    }
}

/// A picture laid over the square between two corners, both in pixels from the top left.
pub(super) fn flat_quad(bitmap: Arc<Bitmap>, rect: Rect, part: [f64; 4], strength: f64) -> Quad {
    Quad {
        place: upright(rect),
        source: Source::Picture(bitmap),
        part,
        tint: [0.0, 0.0, 0.0, strength as f32],
        factor: 0.0,
        nearest: false,
        blend_mode: BLEND_MODE_ALPHA,
    }
}

/// Where the unit square lands to cover `rect`, given in pixels from the top left.
pub(super) fn upright(rect: Rect) -> Transform {
    Transform {
        a: rect.size.width,
        b: 0.0,
        c: 0.0,
        d: -rect.size.height,
        tx: rect.origin.x,
        ty: rect.origin.y + rect.size.height,
    }
}

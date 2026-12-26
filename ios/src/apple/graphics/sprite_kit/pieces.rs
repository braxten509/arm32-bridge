//! A scene as a list of flat pieces in the order they are drawn: sprites, shapes, labels, and particles.
//!
//! Used by `super::render`, which paints the pieces on the processor, and by `super::chip`, which has the
//! graphics chip draw them. Uses `super::{effects, emitters, extra_nodes, lights, node_pictures, node_query, scene}`,
//! `super::{piece_makers, shading, shape_pieces, state, texture, video_nodes}` and `crate::apple::graphics::{drawing, geometry}`.
//!
//! Main parts, in order: `Quad` and `Piece`, `scene_pieces` and `node_pieces`, the walk through the nodes,
//! crops and effects, and quads for whole pictures.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::effects::{effect_of, filtered, is_group, Effect};
use super::emitters::way_to_target;
use super::extra_nodes::crop_mask_node;
use super::lights::{lights_of, Lights};
use super::node_pictures::{label_picture, NodePicture};
use super::node_query::local_transform;
use super::piece_makers::{add_movie, add_particles, add_sprite, add_tiles, clock_seconds, sprite_place};
use super::scene::scene_to_view_transform;
use super::shading::{shade_for, Edge, Shade};
use super::shape_pieces::add_shape;
use super::state::{EMITTERS, LABELS, NODES, SHAPES, SPRITES};
use super::texture::texture_state;
use super::video_nodes::read_movie;
use super::BLEND_MODE_ALPHA;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{self, Rect, Size, Transform};
use crate::apple_objects::runtime::Id;

const MAX_DEPTH: usize = 128;

/// What a quad shows.
#[derive(Clone)]
pub(super) enum Source {
    Picture(Arc<Bitmap>),
    Plain,
}

/// One square on the screen.
pub(super) struct Quad {
    /// Where the unit square lands, in pixels counted from the top left.
    pub(super) place: Transform,
    pub(super) source: Source,
    /// Where in the picture the unit square's origin and far corner are, from 0 to 1, with 0 at the top.
    pub(super) part: [f64; 4],
    /// What a picture's colors are multiplied with, or the color of a plain quad; its alpha is the whole's strength.
    pub(super) tint: [f32; 4],
    pub(super) nearest: bool,
    pub(super) blend_mode: isize,
    /// A game's own shader; the processor draws without it.
    pub(super) shade: Option<Shade>,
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
    /// The content shows only where the mask is.
    Cropped {
        content: Vec<Piece>,
        mask: Vec<Piece>,
        /// As strongly as the mask is opaque, instead of fully wherever it is more than barely there.
        soft: bool,
    },
    /// The content as one picture, drawn by a game's shader.
    Shaded {
        content: Vec<Piece>,
        shade: Shade,
        strength: f32,
        blend_mode: isize,
    },
}

/// The left, top, right, and bottom of everything the pieces can cover.
pub(super) fn box_of(pieces: &[Piece]) -> Option<(f64, f64, f64, f64)> {
    pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Quad(quad) => Some(quad.pixel_box()),
            Piece::Cropped { mask, .. } => box_of(mask),
            Piece::Shaded { content, .. } => box_of(content),
        })
        .reduce(|one, other| {
            (
                one.0.min(other.0),
                one.1.min(other.1),
                one.2.max(other.2),
                one.3.max(other.3),
            )
        })
}

/// Whether any piece needs the colors behind it for more than being laid over them.
pub(super) fn mix_with_behind(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| match piece {
        Piece::Quad(quad) => quad.blend_mode != BLEND_MODE_ALPHA,
        Piece::Cropped { content, soft, .. } => !soft && mix_with_behind(content),
        Piece::Shaded { blend_mode, .. } => *blend_mode != BLEND_MODE_ALPHA,
    })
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
    let lights = lights_of(&items, (width as f64, height as f64));
    pieces_of(items, &Scenery { scale, lights })
}

/// Everything `node` shows, itself included, where `to_pixel` takes its parent's points.
pub(super) fn node_pieces(node: Id, to_pixel: Transform, scale: f64) -> Vec<Piece> {
    let mut items = Vec::new();
    collect(node, to_pixel, 1.0, 0.0, false, &mut items, 0);
    let lights = Lights::default();
    pieces_of(items, &Scenery { scale, lights })
}

/// What all pieces of a picture have in common.
struct Scenery {
    scale: f64,
    lights: Lights,
}

pub(super) struct Item {
    pub(super) node: Id,
    pub(super) to_pixel: Transform,
    pub(super) alpha: f64,
    z_position: f64,
    pub(super) own_scale: (f64, f64),
    mask: Id,
    effect: Option<Effect>,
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
    let z_position = parent_z + own_z;
    let mask = mask_of(node);
    // As measured, a crop node's own alpha does nothing unless it is 0.
    let own_alpha = if mask == 0 { own_alpha } else { 1.0 };
    let alpha = (parent_alpha * own_alpha).clamp(0.0, 1.0);
    let effect = effect_of(node);
    let is_open = mask == 0 && effect.is_none();
    items.push(Item {
        node,
        to_pixel,
        alpha,
        z_position,
        own_scale,
        mask,
        effect,
        depth,
    });
    if is_open {
        for child in children {
            collect(child, to_pixel, alpha, z_position, false, items, depth + 1);
        }
    }
}

/// The items from back to front; those at the same height stay in the order of the tree.
fn pieces_of(mut items: Vec<Item>, scenery: &Scenery) -> Vec<Piece> {
    items.sort_by(|left, right| left.z_position.total_cmp(&right.z_position));
    let mut pieces = Vec::with_capacity(items.len());
    for item in &items {
        if item.mask != 0 {
            pieces.push(cropped(item, scenery));
        } else if let Some(effect) = item.effect {
            pieces.extend(changed(item, effect, scenery));
        } else if let Some(sprite) = read(&SPRITES, item.node, Clone::clone) {
            scenery
                .lights
                .add_shadows(&mut pieces, &sprite, &sprite_place(&sprite, item));
            let first = pieces.len();
            add_sprite(&mut pieces, &sprite, item);
            scenery.lights.light_up(&mut pieces[first..], &sprite);
        } else if let Some(shape) = read(&SHAPES, item.node, Clone::clone) {
            add_shape(&mut pieces, &shape, item, scenery.scale);
        } else if let Some(label) = read(&LABELS, item.node, Clone::clone) {
            let picture = label_picture(item.node, &label, scenery.scale);
            add_picture(&mut pieces, picture, label.blend_mode, item);
        } else if let Some(texture) = read(&EMITTERS, item.node, |emitter| emitter.particle_texture) {
            let texture = texture_state(texture);
            let to_target = way_to_target(item.node);
            let from_target = geometry::invert(to_target).unwrap_or(geometry::IDENTITY);
            let to_pixel = geometry::concat(from_target, item.to_pixel);
            read(&EMITTERS, item.node, |emitter| {
                add_particles(&mut pieces, emitter, texture.as_ref(), (item, to_pixel));
            });
        } else if let Some(movie) = read_movie(item.node, Clone::clone) {
            add_movie(&mut pieces, &movie, item);
        } else {
            add_tiles(&mut pieces, item);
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

/// Everything below `item`, as strong as `alpha` lets it be.
fn below(item: &Item, alpha: f64, scenery: &Scenery) -> Vec<Piece> {
    let children = read(&NODES, item.node, |state| state.children.clone()).unwrap_or_default();
    let mut content = Vec::new();
    for child in children {
        collect(child, item.to_pixel, alpha, 0.0, false, &mut content, item.depth + 1);
    }
    if let Some(lights) = scenery.lights.with_those_in(&content) {
        let scale = scenery.scale;
        return pieces_of(content, &Scenery { scale, lights });
    }
    pieces_of(content, scenery)
}

/// The mask of a crop node; 0 for a node without one.
fn mask_of(node: Id) -> Id {
    Some(crop_mask_node(node)).filter(|&mask| mask != node).unwrap_or(0)
}

/// Whether anything below `node` is cut out or changed as a whole.
fn holds_groups(node: Id, depth: usize) -> bool {
    let children = read(&NODES, node, |state| state.children.clone()).unwrap_or_default();
    depth < MAX_DEPTH
        && children
            .into_iter()
            .any(|child| mask_of(child) != 0 || is_group(child) || holds_groups(child, depth + 1))
}

/// What a crop node shows. As measured, the edge is hard, but one that holds other crops or effects
/// lets as much through as its mask is opaque, and takes no notice of how faint its parents are.
fn cropped(item: &Item, scenery: &Scenery) -> Piece {
    let soft = holds_groups(item.node, item.depth);
    let alpha = if soft { 1.0 } else { item.alpha };

    let mut mask = Vec::new();
    collect(item.mask, item.to_pixel, 1.0, 0.0, false, &mut mask, item.depth + 1);
    Piece::Cropped {
        content: below(item, alpha, scenery),
        mask: pieces_of(mask, scenery),
        soft,
    }
}

/// What an effect node shows: its content through a filter, a shader, or both.
fn changed(item: &Item, effect: Effect, scenery: &Scenery) -> Option<Piece> {
    let content = below(item, 1.0, scenery);
    let (left, top, right, bottom) = box_of(&content)?;
    let size = Size {
        width: right - left,
        height: bottom - top,
    };
    let shade = shade_for(effect.shader, effect.attributes, size, clock_seconds(), Edge::Free);
    let strength = item.alpha as f32;
    if effect.filter == 0 {
        // A shader without text changes nothing.
        let Some(shade) = shade else {
            return Some(Piece::Cropped {
                content: below(item, item.alpha, scenery),
                mask: vec![Piece::Quad(plain_quad(Rect::new(left, top, size.width, size.height)))],
                soft: true,
            });
        };
        return Some(Piece::Shaded {
            content,
            shade,
            strength,
            blend_mode: effect.blend_mode,
        });
    }
    let way = &item.to_pixel;
    let density = (way.a * way.d - way.b * way.c).abs().sqrt();
    let (bitmap, rect) = filtered(item.node, effect.filter, content, density)?;
    let mut quad = flat_quad(bitmap, rect, [0.0, 1.0, 1.0, 0.0], item.alpha);
    (quad.blend_mode, quad.shade) = (effect.blend_mode, shade);
    Some(Piece::Quad(quad))
}

/// A full white box, given in pixels.
fn plain_quad(rect: Rect) -> Quad {
    Quad {
        place: upright(rect),
        source: Source::Plain,
        part: [0.0; 4],
        tint: [1.0; 4],
        nearest: false,
        blend_mode: BLEND_MODE_ALPHA,
        shade: None,
    }
}

/// Where the unit square lands when `rect` is what it stands for.
pub(super) fn place_of(rect: Rect, to_pixel: Transform) -> Transform {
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

pub(super) fn add_picture(pieces: &mut Vec<Piece>, picture: Option<NodePicture>, blend_mode: isize, item: &Item) {
    if let Some(picture) = picture {
        pieces.push(Piece::Quad(Quad {
            place: place_of(picture.rect, item.to_pixel),
            source: Source::Picture(picture.bitmap),
            part: picture.part,
            tint: [1.0, 1.0, 1.0, item.alpha as f32],
            nearest: false,
            blend_mode,
            shade: None,
        }));
    }
}

/// A picture laid over the square between two corners, both in pixels from the top left.
pub(super) fn flat_quad(bitmap: Arc<Bitmap>, rect: Rect, part: [f64; 4], strength: f64) -> Quad {
    Quad {
        place: upright(rect),
        source: Source::Picture(bitmap),
        part,
        tint: [1.0, 1.0, 1.0, strength as f32],
        nearest: false,
        blend_mode: BLEND_MODE_ALPHA,
        shade: None,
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

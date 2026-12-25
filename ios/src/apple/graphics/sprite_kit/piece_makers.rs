//! The pieces of single nodes: sprites with their stretched middles, movies, tile maps, and particles.
//!
//! Used by `super::pieces`, which walks through the nodes. Uses
//! `super::{node_pictures, shading, state, texture, tile_maps, tile_sets, video_nodes}`,
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::properties`.
//!
//! Main parts, in order: shaders of shapes and sprites, sprites, movies and tile maps, and particles.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use super::node_pictures::NodePicture;
use super::pieces::{add_picture, place_of, Item, Piece, Quad, Source};
use super::shading::{shade_for, Edge, Shade};
use super::state::{EmitterState, SpriteState, TextureState};
use super::texture::texture_state;
use super::tile_maps::read_map;
use super::tile_sets::{look_of, TileLook};
use super::video_nodes::Movie;
use super::{BLEND_MODE_ALPHA, FILTERING_NEAREST};
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{self, Rect, Size, Transform};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// A middle this close to the whole picture is not stretched on its own.
const WHOLE_TOLERANCE: f64 = 1e-6;

/// Gives the shape just added the shader its game set for its inside.
pub(super) fn shade_shape(pieces: &mut [Piece], item: &Item) {
    let shader = property_get(item.node, "fillShader").unwrap_or(0) as Id;
    if let (true, Some(Piece::Quad(quad))) = (shader != 0, pieces.last_mut()) {
        let attributes = property_get(item.node, "attributeValues").unwrap_or(0) as Id;
        quad.shade = shade_on(&quad.place, shader, attributes, Edge::Picture);
    }
}

/// A shader for what is drawn at `place`; its size is the one on the screen, in pixels.
fn shade_on(place: &Transform, shader: Id, attributes: Id, edge: Edge) -> Option<Shade> {
    if shader == 0 {
        return None;
    }
    let size = Size {
        width: place.a.hypot(place.b),
        height: place.c.hypot(place.d),
    };
    shade_for(shader, attributes, size, clock_seconds(), edge)
}

// ----- Sprites -----

pub(super) fn add_sprite(pieces: &mut Vec<Piece>, sprite: &SpriteState, item: &Item) {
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
        let place = place_of(Rect::new(left, bottom, width, height), item.to_pixel);
        let shade = shade_on(&place, sprite.shader, sprite.attribute_values, Edge::Free);
        pieces.push(Piece::Quad(Quad {
            place,
            source: Source::Plain,
            part: [0.0, 1.0, 1.0, 0.0],
            tint: [red, green, blue, strength * item.alpha as f32],
            factor: 1.0,
            nearest: false,
            blend_mode: sprite.blend_mode,
            shade,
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
            let place = place_of(rect, item.to_pixel);
            let shade = shade_on(&place, sprite.shader, sprite.attribute_values, Edge::Free);
            pieces.push(Piece::Quad(Quad {
                place,
                source: Source::Picture(bitmap.clone()),
                part: part_of(texture, (column.first, row.first, column.last, row.last)),
                tint: [red, green, blue, item.alpha as f32],
                factor: sprite.color_blend_factor.clamp(0.0, 1.0) as f32,
                nearest: texture.filtering_mode == FILTERING_NEAREST,
                blend_mode: sprite.blend_mode,
                shade,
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

// ----- Movies and tile maps -----

pub(super) fn add_movie(pieces: &mut Vec<Piece>, movie: &Movie, item: &Item) {
    if let Some(bitmap) = &movie.picture {
        let picture = NodePicture {
            bitmap: bitmap.clone(),
            rect: movie.rect(),
            part: [0.0, 1.0, 1.0, 0.0],
        };
        add_picture(pieces, Some(picture), BLEND_MODE_ALPHA, item);
    }
}

/// A tile's texture with its bitmap, and how it lies.
type SeenTile = Option<(TextureState, Arc<Bitmap>, TileLook)>;

pub(super) fn add_tiles(pieces: &mut Vec<Piece>, item: &Item) {
    read_map(item.node, |map| {
        let seconds = clock_seconds();
        let mut known: HashMap<Id, SeenTile> = HashMap::new();
        let [red, green, blue, _] = map.color.map(|channel| channel as f32);
        for (definition, middle) in map.shown() {
            let seen = known.entry(definition).or_insert_with(|| {
                let look = look_of(definition, seconds)?;
                let texture = texture_state(look.texture)?;
                let bitmap = texture.bitmap.clone()?;
                Some((texture, bitmap, look))
            });
            let Some((texture, bitmap, look)) = seen else { continue };
            let (sine, cosine) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][look.turns.rem_euclid(4) as usize];
            let turned = Transform {
                a: cosine,
                b: sine,
                c: -sine,
                d: cosine,
                tx: middle.x,
                ty: middle.y,
            };
            let Size { width, height } = look.size;
            let rect = Rect::new(-width / 2.0, -height / 2.0, width, height);
            let across = if look.flipped.0 { (1.0, 0.0) } else { (0.0, 1.0) };
            let up = if look.flipped.1 { (1.0, 0.0) } else { (0.0, 1.0) };
            pieces.push(Piece::Quad(Quad {
                place: place_of(rect, geometry::concat(turned, item.to_pixel)),
                source: Source::Picture(bitmap.clone()),
                part: part_of(texture, (across.0, up.0, across.1, up.1)),
                tint: [red, green, blue, item.alpha as f32],
                factor: map.color_blend_factor as f32,
                nearest: texture.filtering_mode == FILTERING_NEAREST,
                blend_mode: map.blend_mode,
                shade: None,
            }));
        }
    });
}

/// Seconds since the first tile was drawn, for tiles that move.
pub(super) fn clock_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

// ----- Particles -----

/// `to_pixel` takes the points the particles move in.
pub(super) fn add_particles(
    pieces: &mut Vec<Piece>,
    emitter: &EmitterState,
    texture: Option<&TextureState>,
    (item, to_pixel): (&Item, Transform),
) {
    let shown = texture.and_then(|state| state.bitmap.as_ref().map(|bitmap| (state, bitmap)));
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
            place: place_of(rect, geometry::concat(turned, to_pixel)),
            source,
            part,
            tint: [red, green, blue, alpha * strength],
            factor: particle.color_blend as f32,
            nearest: false,
            blend_mode: emitter.particle_blend_mode,
            shade: None,
        }));
    }
}

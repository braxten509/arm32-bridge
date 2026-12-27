//! `SKEffectNode`: everything below a node made into one picture that a filter or a shader changes.
//!
//! Used by `super::pieces`, which asks for each node's `Effect`; `super::extra_nodes` tells when a node gets one, and
//! `super::state` forgets its picture. Uses `super::{bridge, chip, pieces, render}`, Core Image through messages,
//! `graphics::{drawing, geometry}` and `apple_objects::runtime`.
//!
//! A filter runs on the processor. Its picture is kept until what is below the node, or the filter, changes.
//!
//! Main parts, in order: `Effect`, `effect_of`, `filtered`, whether anything changed, and the filter itself.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::bridge::{class_is, send_rect};
use super::chip::pieces_bitmap;
use super::pieces::{box_of, Piece, Source};
use super::render::paint_pieces;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{self, Bitmap};
use crate::apple::graphics::geometry::{self, Rect, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// The longest side of the picture a filter works on; larger ones are made smaller first.
const MOST_PIXELS: f64 = 1024.0;
/// Measured on Apple's: a filter works on a picture with so many pixels a point of its node, on every screen.
const PIXELS_PER_POINT: f64 = 2.0;
/// How far a filter's picture may reach beyond what it was given, as a part of that.
const MOST_GROWTH: f64 = 1.0;

static ANY_EFFECTS: AtomicBool = AtomicBool::new(false);

/// What changes the picture of all below a node.
#[derive(Clone, Copy)]
pub(super) struct Effect {
    pub(super) filter: Id,
    pub(super) shader: Id,
    pub(super) attributes: Id,
    pub(super) blend_mode: isize,
}

/// Called when an effect node gets a filter or a shader; until then no node is asked for one.
pub(super) fn note_effect() {
    ANY_EFFECTS.store(true, Ordering::Relaxed);
}

/// Whether an effect node's effects are on; for a scene they are off until the game says otherwise.
pub(super) fn is_enabled(node: Id) -> bool {
    property_get(node, "enableEffects").map_or_else(|| !class_is(node, "SKScene"), |value| value != 0)
}

pub(super) fn effect_of(node: Id) -> Option<Effect> {
    if !ANY_EFFECTS.load(Ordering::Relaxed) {
        return None;
    }
    let held = |key| property_get(node, key).unwrap_or(0) as Id;
    let (filter, shader) = (held("filter"), held("effectShader"));
    if (filter == 0 && shader == 0) || !is_enabled(node) {
        return None;
    }
    Some(Effect {
        filter,
        shader,
        attributes: held("attributeValues"),
        blend_mode: held("effectBlendMode") as isize,
    })
}

/// Whether a node's children are drawn as one picture, even with nothing to change about it.
pub(super) fn is_group(node: Id) -> bool {
    class_is(node, "SKEffectNode") && is_enabled(node)
}

struct Kept {
    look: u64,
    picture: Arc<Bitmap>,
    rect: Rect,
}

static PICTURES: Mutex<Option<HashMap<Id, Kept>>> = Mutex::new(None);

pub(super) fn forget_effect(node: Id) {
    let mut kept = PICTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(kept) = kept.as_mut() {
        kept.remove(&node);
    }
}

/// What `filter` makes of `content`, and where that lies in pixels from the top left. `density`
/// is how many pixels a point of the node is.
pub(super) fn filtered(node: Id, filter: Id, content: Vec<Piece>, density: f64) -> Option<(Arc<Bitmap>, Rect)> {
    let (left, top, right, bottom) = box_of(&content)?;
    let (left, top) = (left.floor(), top.floor());
    let (wide, high) = (right.ceil() - left, bottom.ceil() - top);
    if !(wide >= 1.0 && high >= 1.0 && wide.is_finite() && high.is_finite()) {
        return None;
    }
    let look = look_of(filter, is_centered(node), &content);
    {
        let kept = PICTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(kept) = kept.as_ref().and_then(|kept| kept.get(&node)) {
            if kept.look == look {
                return Some((kept.picture.clone(), kept.rect));
            }
        }
    }
    let sharp = if density > 0.0 { PIXELS_PER_POINT / density } else { 1.0 };
    let smaller = (MOST_PIXELS / wide.max(high)).min(sharp);
    let into = Transform {
        a: smaller,
        b: 0.0,
        c: 0.0,
        d: smaller,
        tx: -left * smaller,
        ty: -top * smaller,
    };
    let content: Vec<Piece> = content.into_iter().map(|piece| moved(piece, into)).collect();
    let (width, height) = ((wide * smaller).ceil() as usize, (high * smaller).ceil() as usize);
    let below = pieces_bitmap(&content, (width, height)).unwrap_or_else(|| paint_pieces(&content, (width, height)));
    let (picture, place) = run(node, filter, below)?;
    let rect = Rect::new(
        left + place.origin.x / smaller,
        top + place.origin.y / smaller,
        place.size.width / smaller,
        place.size.height / smaller,
    );
    let mut kept = PICTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let new = Kept {
        look,
        picture: picture.clone(),
        rect,
    };
    kept.get_or_insert_with(HashMap::new).insert(node, new);
    Some((picture, rect))
}

fn moved(piece: Piece, by: Transform) -> Piece {
    let all = |pieces: Vec<Piece>| pieces.into_iter().map(|piece| moved(piece, by)).collect();
    match piece {
        Piece::Quad(mut quad) => {
            quad.place = geometry::concat(quad.place, by);
            Piece::Quad(quad)
        }
        Piece::Cropped { content, mask, soft } => Piece::Cropped {
            content: all(content),
            mask: all(mask),
            soft,
        },
        Piece::Shaded {
            content,
            shade,
            strength,
            blend_mode,
        } => Piece::Shaded {
            content: all(content),
            shade,
            strength,
            blend_mode,
        },
    }
}

// ----- Whether anything changed -----

/// A number that is another one when the filter's settings or anything below the node are others.
fn look_of(filter: Id, centered: bool, content: &[Piece]) -> u64 {
    let mut hasher = DefaultHasher::new();
    filter.hash(&mut hasher);
    for key in collections::array_items(runtime::send(filter, "inputKeys", &[])) {
        // Both are set anew before the filter runs.
        let name = string::get(key);
        if name == "inputImage" || centered && name == "inputCenter" {
            continue;
        }
        let value = runtime::send(filter, "valueForKey:", &[key]);
        let number = if value == 0 {
            0
        } else {
            runtime::send(value, "hash", &[])
        };
        number.hash(&mut hasher);
    }
    add_look(content, &mut hasher);
    hasher.finish()
}

fn add_look(pieces: &[Piece], hasher: &mut DefaultHasher) {
    pieces.len().hash(hasher);
    for piece in pieces {
        match piece {
            Piece::Quad(quad) => {
                let place = &quad.place;
                for number in [place.a, place.b, place.c, place.d, place.tx, place.ty] {
                    number.to_bits().hash(hasher);
                }
                quad.part.map(f64::to_bits).hash(hasher);
                quad.tint.map(f32::to_bits).hash(hasher);
                quad.blend_mode.hash(hasher);
                match &quad.source {
                    Source::Picture(bitmap) => (Arc::as_ptr(bitmap) as usize).hash(hasher),
                    Source::Plain => 1usize.hash(hasher),
                }
                if let Some(shade) = &quad.shade {
                    shade.add_look(hasher);
                }
            }
            Piece::Cropped { content, mask, soft } => {
                soft.hash(hasher);
                add_look(content, hasher);
                add_look(mask, hasher);
            }
            Piece::Shaded { content, shade, .. } => {
                add_look(content, hasher);
                shade.add_look(hasher);
            }
        }
    }
}

// ----- The filter -----

fn is_centered(node: Id) -> bool {
    property_get(node, "centerFilter").is_none_or(|value| value != 0)
}

/// Runs the filter: what it makes, and where that lies from the given picture's top left.
fn run(node: Id, filter: Id, below: Bitmap) -> Option<(Arc<Bitmap>, Rect)> {
    let (wide, high) = (below.width as f64, below.height as f64);
    let picture = drawing::make_image(below);
    let image = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[picture]);
    counted::release(picture);
    let [key, center] = ["inputImage", "inputCenter"].map(|name| counted::autorelease(string::make(name)));
    let has_center = collections::array_items(runtime::send(filter, "inputKeys", &[]))
        .iter()
        .any(|key| string::get(*key) == "inputCenter");
    if is_centered(node) && has_center {
        let class = runtime::class_named("CIVector");
        let selector = runtime::sel("vectorWithX:Y:");
        if let Some(implementation) = runtime::imp_for(class, selector) {
            let make: extern "C" fn(Id, usize, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
            let middle = make(class, selector, wide / 2.0, high / 2.0);
            runtime::send(filter, "setValue:forKey:", &[middle, center]);
        }
    }
    runtime::send(filter, "setValue:forKey:", &[image, key]);
    let made = runtime::send(filter, "outputImage", &[]);
    if made == 0 {
        return None;
    }
    let extent = send_rect(made, "extent");
    // Some filters go on for ever; what is far outside is not shown.
    let left = extent.origin.x.max(-wide * MOST_GROWTH).floor();
    let low = extent.origin.y.max(-high * MOST_GROWTH).floor();
    let right = (extent.origin.x + extent.size.width)
        .min(wide * (1.0 + MOST_GROWTH))
        .ceil();
    let up = (extent.origin.y + extent.size.height)
        .min(high * (1.0 + MOST_GROWTH))
        .ceil();
    if !(right > left && up > low) {
        return None;
    }
    let area = Rect::new(left, low, right - left, up - low);
    let context = plain_context();
    let selector = runtime::sel("createCGImage:fromRect:");
    let implementation = runtime::imp_for(context, selector)?;
    let create: extern "C" fn(Id, usize, Id, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    let picture = create(context, selector, made, area);
    let bitmap = drawing::image_bitmap(picture);
    counted::release(picture);
    // Core Image counts from the bottom.
    Some((bitmap?, Rect::new(left, high - up, right - left, up - low)))
}

/// Draws what filters make. As on Apple's system, an effect node's filter reckons with the colors as they are, not with
/// how much light they stand for.
fn plain_context() -> Id {
    static CONTEXT: OnceLock<Id> = OnceLock::new();
    *CONTEXT.get_or_init(|| {
        let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
        let options = collections::dictionary_from(&[(string::hand_out("working_color_space"), null)]);
        let made = runtime::send(runtime::class_named("CIContext"), "contextWithOptions:", &[options]);
        counted::release(options);
        counted::retain(made)
    })
}

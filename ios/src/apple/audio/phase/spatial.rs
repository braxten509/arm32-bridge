//! Where things stand, which way they face, and what walls in between let through.
//!
//! Used by `super::levels` to turn the scene into each voice's levels. Uses `super::scene_objects`
//! for transforms and `super::render::BANDS` for the low, middle and high parts of the sound.
//!
//! Main parts, in order: `Placed`, directivity of cones and cardioids, then occluders.

use super::render::BANDS;
use super::scene_objects::{world_transform_of, BOUND_NAMES};
use crate::apple::core_data::collections;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// The frequency that stands for each part of the sound.
const BAND_HERTZ: [f64; BANDS] = [200.0, 1400.0, 8000.0];
const DEEPEST_SCENE: usize = 32;

/// How much of each part gets through a wall of each `PHASEMaterialPreset`.
const MATERIALS: [(&[u8; 4], [f32; BANDS]); 6] = [
    (b"mCrd", [0.60, 0.40, 0.25]),
    (b"mGls", [0.35, 0.20, 0.15]),
    (b"mBrk", [0.10, 0.05, 0.02]),
    (b"mCcr", [0.05, 0.02, 0.01]),
    (b"mDrw", [0.25, 0.12, 0.07]),
    (b"mWod", [0.20, 0.10, 0.06]),
];
/// A wall of no known material.
const PLAIN_WALL: [f32; BANDS] = [0.25, 0.12, 0.07];

/// A scene object's place and two of its directions.
pub(super) struct Placed {
    pub(super) position: [f32; 3],
    pub(super) right: [f32; 3],
    /// The object looks along its negative z axis.
    pub(super) forward: [f32; 3],
}

pub(super) fn place(object: Id) -> Placed {
    let world = world_transform_of(object);
    let axis = |column: usize, sign: f32| {
        let [x, y, z, _] = world.columns[column];
        normalized([x * sign, y * sign, z * sign])
    };
    Placed {
        position: world.translation(),
        right: axis(0, 1.0),
        forward: axis(2, -1.0),
    }
}

pub(super) fn dot(first: [f32; 3], second: [f32; 3]) -> f32 {
    first.iter().zip(second).map(|(a, b)| a * b).sum()
}

pub(super) fn normalized(vector: [f32; 3]) -> [f32; 3] {
    let length = dot(vector, vector).sqrt();
    match length > 1e-6 {
        true => vector.map(|part| part / length),
        false => [0.0; 3],
    }
}

fn number(object: Id, name: &'static str, otherwise: f64) -> f64 {
    property_get(object, name).map_or(otherwise, f64::from_bits)
}

/// How loud each part is toward a direction whose angle to the front has `cosine`.
pub(super) fn directivity(model: Id, cosine: f32) -> [f32; BANDS] {
    if model == 0 {
        return [1.0; BANDS];
    }
    let cone = runtime::is_kind_of(model, runtime::class_named("PHASEConeDirectivityModelParameters"));
    let cosine = f64::from(cosine.clamp(-1.0, 1.0));
    let mut subbands: Vec<(f64, f64)> =
        collections::array_items(property_get(model, "subbandParameters").unwrap_or(0) as Id)
            .into_iter()
            .map(|subband| {
                let gain = match cone {
                    true => cone_gain(subband, cosine.acos().to_degrees()),
                    false => {
                        let pattern = number(subband, "pattern", 0.0).clamp(0.0, 1.0);
                        let sharpness = number(subband, "sharpness", 1.0).max(1.0);
                        ((1.0 - pattern) + pattern * cosine).abs().powf(sharpness)
                    }
                };
                (number(subband, "frequency", 1000.0).max(1.0), gain)
            })
            .collect();
    if subbands.is_empty() {
        return [1.0; BANDS];
    }
    subbands.sort_by(|first, second| first.0.total_cmp(&second.0));
    BAND_HERTZ.map(|hertz| at_frequency(&subbands, hertz) as f32)
}

/// The angles of a cone are its whole openings, so half of each is measured from the front.
fn cone_gain(subband: Id, angle: f64) -> f64 {
    let inner = number(subband, "innerAngle", 360.0) / 2.0;
    let outer = (number(subband, "outerAngle", 360.0) / 2.0).max(inner);
    let outside = number(subband, "outerGain", 1.0);
    if angle <= inner {
        1.0
    } else if angle >= outer {
        outside
    } else {
        1.0 + (outside - 1.0) * (angle - inner) / (outer - inner)
    }
}

/// Reads between the subbands on a logarithmic frequency scale, holding the ends.
fn at_frequency(subbands: &[(f64, f64)], hertz: f64) -> f64 {
    let above = subbands.iter().position(|&(frequency, _)| frequency >= hertz);
    match above {
        Some(0) => subbands[0].1,
        None => subbands[subbands.len() - 1].1,
        Some(index) => {
            let (low, high) = (subbands[index - 1], subbands[index]);
            let part = (hertz / low.0).ln() / (high.0 / low.0).ln();
            low.1 + (high.1 - low.1) * part
        }
    }
}

/// What the occluders under `root` let through of a sound going from `from` to `to`.
pub(super) fn occlusion(root: Id, from: [f32; 3], to: [f32; 3]) -> [f32; BANDS] {
    let mut through = [1.0; BANDS];
    let occluder_class = runtime::class_named("PHASEOccluder");
    let mut waiting = vec![(root, 0)];
    while let Some((object, depth)) = waiting.pop() {
        if object == 0 || depth > DEEPEST_SCENE {
            continue;
        }
        if runtime::is_kind_of(object, occluder_class) {
            for wall in walls_crossed(object, from, to) {
                for (band, part) in through.iter_mut().enumerate() {
                    *part *= wall[band];
                }
            }
        }
        let children = collections::array_items(property_get(object, "children").unwrap_or(0) as Id);
        waiting.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    through
}

/// The transmission of each shape of `occluder` that the straight way passes through.
fn walls_crossed(occluder: Id, from: [f32; 3], to: [f32; 3]) -> Vec<[f32; BANDS]> {
    let inverse = world_transform_of(occluder).inverse();
    let (start, end) = (inverse.apply(from), inverse.apply(to));
    collections::array_items(property_get(occluder, "shapes").unwrap_or(0) as Id)
        .into_iter()
        .filter(|&shape| {
            let bound = |index: usize| {
                let usual = if index < 3 { -1.0 } else { 1.0 };
                number(shape, BOUND_NAMES[index], usual) as f32
            };
            crosses(
                start,
                end,
                [bound(0), bound(1), bound(2)],
                [bound(3), bound(4), bound(5)],
            )
        })
        .map(material_of)
        .collect()
}

/// Whether the segment from `start` to `end` passes through the box from `low` to `high`.
fn crosses(start: [f32; 3], end: [f32; 3], low: [f32; 3], high: [f32; 3]) -> bool {
    let (mut entered, mut left) = (0.0f32, 1.0f32);
    for axis in 0..3 {
        let step = end[axis] - start[axis];
        if step.abs() < 1e-9 {
            if start[axis] < low[axis] || start[axis] > high[axis] {
                return false;
            }
            continue;
        }
        let first = (low[axis] - start[axis]) / step;
        let second = (high[axis] - start[axis]) / step;
        entered = entered.max(first.min(second));
        left = left.min(first.max(second));
    }
    entered <= left
}

fn material_of(shape: Id) -> [f32; BANDS] {
    let elements = collections::array_items(property_get(shape, "elements").unwrap_or(0) as Id);
    let material = elements
        .first()
        .map_or(0, |&element| property_get(element, "material").unwrap_or(0) as Id);
    let preset = property_get(material, "preset").unwrap_or(0) as u32;
    let code = preset.to_be_bytes();
    MATERIALS
        .iter()
        .find(|(known, _)| **known == code)
        .map_or(PLAIN_WALL, |&(_, through)| through)
}

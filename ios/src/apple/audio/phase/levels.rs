//! Works out how loud, how fast and how muffled each voice is right now.
//!
//! Used by `super::control`'s turn through `super::sound_events`. Uses `super::{event_tree,
//! branches, math_and_models, spatial}` and the engine's scene.
//!
//! Main parts, in order: `Surroundings`, meta parameter values, conditions of switch and blend
//! nodes, then `set_levels`.

use std::f32::consts::FRAC_PI_4;

use super::branches::Range;
use super::event_tree::{Condition, Layer};
use super::math_and_models::{distance_gain, evaluate_envelope, shape_curve};
use super::spatial::{directivity, dot, normalized, occlusion, place};
use crate::apple::core_data::string;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// What every voice of one engine shares.
pub(super) struct Surroundings {
    pub(super) root_object: Id,
    pub(super) units_per_meter: f64,
    /// Groups that are soloed silence all the others.
    pub(super) any_solo: bool,
}

fn number(object: Id, name: &'static str, otherwise: f64) -> f64 {
    property_get(object, name).map_or(otherwise, f64::from_bits)
}

fn object(of: Id, name: &'static str) -> Id {
    property_get(of, name).unwrap_or(0) as Id
}

/// The number a number meta parameter holds now.
pub(super) fn meta_number(meta: Id) -> Option<f64> {
    if meta == 0 {
        return None;
    }
    let value = object(meta, "value");
    let selector = runtime::sel("doubleValue");
    let implementation = runtime::imp_for(value, selector)?;
    // SAFETY: `doubleValue` takes nothing and returns a double.
    let read: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(read(value, selector))
}

/// How far the value lies from `start`, where the level is zero, to `full`, where it is one.
fn faded(value: f64, start: f64, full: f64, curve: isize) -> f64 {
    let span = full - start;
    if span.abs() < f64::EPSILON {
        return if value >= start { 1.0 } else { 0.0 };
    }
    shape_curve(((value - start) / span).clamp(0.0, 1.0), curve)
}

/// The level of one blend range for an input value.
fn range_level(range: &Range, value: f64) -> f64 {
    match *range {
        Range::Below { bound, full, curve } => match value <= bound {
            true => faded(value, bound, full, curve),
            false => 0.0,
        },
        Range::Above { bound, full, curve } => match value >= bound {
            true => faded(value, bound, full, curve),
            false => 0.0,
        },
        Range::Between {
            low,
            high,
            full_low,
            full_high,
            low_curve,
            high_curve,
        } => {
            if value < low || value > high {
                0.0
            } else if value < full_low {
                faded(value, low, full_low, low_curve)
            } else if value > full_high {
                faded(value, high, full_high, high_curve)
            } else {
                1.0
            }
        }
        Range::Envelope(envelope) => evaluate_envelope(envelope, value),
    }
}

fn condition_level(condition: &Condition, meters: f64) -> f32 {
    match condition {
        Condition::Switch {
            meta,
            label,
            labels,
            first,
        } => {
            let current = string::get(object(*meta, "value"));
            let open = current == *label || (*first && !labels.contains(&current));
            f32::from(u8::from(open))
        }
        Condition::Blend { meta, range } => {
            let input = match *meta {
                0 => meters,
                meta => meta_number(meta).unwrap_or(0.0),
            };
            range_level(range, input) as f32
        }
    }
}

/// The send level of one of the pipeline's three paths, zero when the pipeline lacks it.
fn path_level(pipeline: Id, path: &'static str) -> Option<f32> {
    let entry = object(pipeline, path);
    (entry != 0).then(|| number(entry, "sendLevel", 1.0) as f32)
}

/// Sets the levels of one voice from everything that bears on it now.
pub(super) fn set_levels(layer: &Layer, surroundings: &Surroundings) {
    let mut gain = layer.level;
    let mut rate = layer.rate;
    if layer.group != 0 {
        let muted = property_get(layer.group, "isMuted").unwrap_or(0) != 0;
        let soloed = property_get(layer.group, "isSoloed").unwrap_or(0) != 0;
        if muted || (surroundings.any_solo && !soloed) {
            gain = 0.0;
        }
        gain *= number(layer.group, "gain", 1.0) as f32;
        rate *= number(layer.group, "rate", 1.0);
    } else if surroundings.any_solo {
        gain = 0.0;
    }
    if layer.mixer != 0 {
        gain *= number(layer.mixer, "gain", 1.0) as f32;
        gain *= meta_number(object(layer.mixer, "gainMetaParameter")).unwrap_or(1.0) as f32;
    }
    gain *= meta_number(layer.gain_meta).unwrap_or(1.0) as f32;
    rate *= meta_number(layer.rate_meta).unwrap_or(1.0);
    for of in [layer.listener, layer.source] {
        if of != 0 {
            gain *= number(of, "gain", 1.0) as f32;
        }
    }

    let definition = layer.mixer_definition;
    let mut bands = [1.0; 3];
    let mut pan = None;
    let mut meters = 0.0;
    if layer.source != 0 && layer.listener != 0 {
        let source = place(layer.source);
        let listener = place(layer.listener);
        let delta = std::array::from_fn(|axis| source.position[axis] - listener.position[axis]);
        let units = f64::from(dot(delta, delta).sqrt());
        meters = units / surroundings.units_per_meter.max(1e-6);
        gain *= distance_gain(object(definition, "distanceModelParameters"), meters);
        let toward_source = normalized(delta);
        let toward_listener = toward_source.map(|part| -part);
        if units > 1e-4 {
            let of_source = directivity(
                object(definition, "sourceDirectivityModelParameters"),
                dot(source.forward, toward_listener),
            );
            let of_listener = directivity(
                object(definition, "listenerDirectivityModelParameters"),
                dot(listener.forward, toward_source),
            );
            let through = occlusion(surroundings.root_object, source.position, listener.position);
            bands = std::array::from_fn(|band| of_source[band] * of_listener[band] * through[band]);
        }
        pan = Some(dot(toward_source, listener.right).clamp(-1.0, 1.0));
    }
    for condition in &layer.conditions {
        gain *= condition_level(condition, meters);
    }

    let pipeline = object(definition, "spatialPipeline");
    let direct = match pipeline {
        0 => 1.0,
        pipeline => path_level(pipeline, "directPath").unwrap_or(0.0),
    };
    let late = path_level(pipeline, "lateReverb").unwrap_or(0.0);
    let early = path_level(pipeline, "earlyReflections").unwrap_or(0.0) * 0.5;
    let send = late.max(early);

    // With only the direct path switched off, the voice still has to reach the reverb.
    let carried = if direct > 0.0 { direct } else { 1.0 };
    let gain = (gain * carried).clamp(0.0, 4.0);
    let (left, right) = match pan {
        Some(pan) => {
            let angle = (pan + 1.0) * FRAC_PI_4;
            (gain * angle.cos(), gain * angle.sin())
        }
        None => (gain, gain),
    };
    layer.voice.left.set(left);
    layer.voice.right.set(right);
    layer.voice.send.set(send / carried);
    layer.voice.rate.set(rate.clamp(0.0625, 16.0) as f32);
    for (band, level) in bands.into_iter().enumerate() {
        layer.voice.bands[band].set(level);
    }
}

/// Whether any of the engine's groups is soloed.
pub(super) fn any_soloed(groups: &[Id]) -> bool {
    groups
        .iter()
        .any(|&group| property_get(group, "isSoloed").unwrap_or(0) != 0)
}

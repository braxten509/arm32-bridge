//! The distortion effect: pushes the sound against its limits until it growls.
//!
//! Used by `super::Effect` for `AVAudioUnitDistortion`. Apple's twenty-two presets are mixes of a
//! rounder squeeze, fewer steps, fewer frames and a narrower tone; this has the same four parts.
//!
//! Main parts, in order: `Shape` of a preset, `Distortion` and its rendering.

use super::super::rate_reader::Block;
use super::filters::Filter;
use super::{from_decibels, Numbers};

/// What a preset does besides squeezing.
struct Shape {
    /// Loudness steps between silence and full; 0 leaves them all.
    steps: f32,
    /// Keeps one frame of this many.
    hold: usize,
    /// The highest tone let through, 0 for all.
    highest: f64,
}

/// By `AVAudioUnitDistortionPreset`: first drums, then multi-tap echoes and speech effects.
fn shape(preset: i64) -> Shape {
    let (steps, hold, highest) = match preset {
        0 => (8.0, 2, 0.0),
        1 | 2 => (0.0, 1, 0.0),
        3 => (0.0, 1, 3500.0),
        11 => (24.0, 6, 3000.0),
        12 => (12.0, 4, 0.0),
        13..=16 => (32.0, 3, 5000.0),
        17 => (0.0, 1, 3200.0),
        18..=21 => (16.0, 2, 4000.0),
        _ => (0.0, 1, 0.0),
    };
    Shape { steps, hold, highest }
}

#[derive(Default)]
pub struct Distortion {
    held: [f32; 2],
    count: usize,
    filter: Option<(f64, f64, Filter)>,
}

/// Output trim applied to the waveshaped wet path to match Apple's distortion headroom.
const WET_OUTPUT_TRIM: f32 = 0.72;

impl Distortion {
    pub fn render(&mut self, input: &Block, numbers: &Numbers, rate: f64) -> Block {
        let shape = shape(numbers.get("preset") as i64);
        let push = from_decibels(numbers.get("preGain") as f32);
        if shape.highest > 0.0
            && self
                .filter
                .is_none_or(|(highest, at, _)| highest != shape.highest || at != rate)
        {
            self.filter = Some((shape.highest, rate, Filter::low_pass(shape.highest, rate)));
        }
        let mut out = Vec::with_capacity(input.samples.len());
        for frame in input.samples.chunks_exact(input.channels) {
            if self.count == 0 {
                for (held, sample) in self.held.iter_mut().zip(frame) {
                    let squeezed = (sample * push).tanh();
                    let shaped = match shape.steps > 0.0 {
                        true => (squeezed * shape.steps).round() / shape.steps,
                        false => squeezed,
                    };
                    *held = shaped * WET_OUTPUT_TRIM;
                }
            }
            self.count = (self.count + 1) % shape.hold;
            for channel in 0..input.channels {
                let sample = self.held[channel];
                out.push(match self.filter.as_mut() {
                    Some((_, _, filter)) if shape.highest > 0.0 => filter.next(channel, sample),
                    _ => sample,
                });
            }
        }
        Block {
            channels: input.channels,
            samples: out,
        }
    }
}

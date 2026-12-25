//! The delay effect: the sound once more, a little later, again and again.
//!
//! Used by `super::Effect` for `AVAudioUnitDelay`. Uses `super::{filters, Numbers}`.
//!
//! Main parts, in order: `Delay` and its rendering.

use super::super::rate_reader::Block;
use super::filters::Filter;
use super::{Numbers, FULL_MIX};

/// Apple's longest delay, in seconds.
const LONGEST: f64 = 2.0;
/// Echoes softer than this are over.
const SILENCE: f32 = 1e-5;
/// The strongest feedback that still dies away.
const MOST_FEEDBACK: f32 = 0.99;

#[derive(Default)]
pub struct Delay {
    /// The last sounds, as pairs of left and right, in a ring as long as the longest delay.
    ring: Vec<[f32; 2]>,
    place: usize,
    /// Frames between a sound and its echo.
    frames: usize,
    filter: Option<(f64, f64, Filter)>,
    /// Frames since something was loud enough to come back.
    quiet_frames: usize,
}

impl Delay {
    pub fn is_ringing(&self) -> bool {
        self.quiet_frames < self.frames
    }

    pub fn render(&mut self, input: &Block, numbers: &Numbers, rate: f64) -> Block {
        let frames = (numbers.get("delayTime").clamp(0.0, LONGEST) * rate).round() as usize;
        let feedback = (numbers.get("feedback") as f32 / FULL_MIX).clamp(-MOST_FEEDBACK, MOST_FEEDBACK);
        let highest = numbers.get("lowPassCutoff");
        // One ring for every delay, so that a change of it neither clicks nor takes new memory.
        let length = (LONGEST * rate).ceil() as usize + 1;
        if self.ring.len() != length {
            self.ring = vec![[0.0; 2]; length];
            self.place = 0;
        }
        self.frames = frames;
        if self.filter.is_none_or(|(known, at, _)| known != highest || at != rate) {
            self.filter = Some((highest, rate, Filter::low_pass(highest, rate)));
        }
        let Some((_, _, filter)) = self.filter.as_mut() else {
            return input.clone();
        };
        let mut out = Vec::with_capacity(input.samples.len());
        for frame in 0..input.samples.len() / input.channels {
            let (left, right) = input.frame(frame);
            let now = [left, right];
            let mut heard = self.ring[(self.place + self.ring.len() - frames) % self.ring.len()];
            if frames == 0 {
                heard = now;
            }
            for (channel, sample) in heard.iter_mut().enumerate() {
                *sample = filter.next(channel, *sample);
            }
            let kept = [now[0] + heard[0] * feedback, now[1] + heard[1] * feedback];
            self.quiet_frames = match kept.iter().any(|sample| sample.abs() > SILENCE) {
                true => 0,
                false => self.quiet_frames.saturating_add(1),
            };
            self.ring[self.place] = kept;
            self.place = (self.place + 1) % self.ring.len();
            out.extend_from_slice(&heard[..input.channels]);
        }
        Block {
            channels: input.channels,
            samples: out,
        }
    }
}

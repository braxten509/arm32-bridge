//! Makes sound longer or shorter without changing how high it is.
//!
//! Used by `super::Effect` for `AVAudioUnitTimePitch`. The method is the public one called WSOLA:
//! short stretches of the sound are laid over each other, each taken from where it fits the last.
//!
//! Main parts, in order: `Stretch`, reading, laying the next stretch, and finding the best fit.

use super::super::rate_reader::Block;

/// Frames of one stretch, half of which overlap the next, and how far to look for a better fit.
const WINDOW: usize = 2048;
const HALF: usize = WINDOW / 2;
const SEARCH: usize = 512;
/// Only every few frames are compared, which is enough to find a fit.
const COMPARE_STEP: usize = 4;
const SAME_SPEED: f64 = 1e-6;
/// More frames than this are never taken in at once.
pub const MOST_AT_ONCE: usize = (WINDOW + SEARCH) * 2;

#[derive(Default)]
pub struct Stretch {
    channels: usize,
    /// Sound taken in, and where in it the next stretch should start.
    taken: Vec<f32>,
    place: f64,
    /// Where the last stretch was really taken from.
    last: Option<usize>,
    /// The second half of the last stretch, faded out, and frames ready to give.
    tail: Vec<f32>,
    ready: Vec<f32>,
    /// Frames of silence taken in since the last sound.
    quiet_frames: usize,
}

impl Stretch {
    pub fn read(
        &mut self,
        frames: usize,
        speed: f64,
        channels: usize,
        make: &mut dyn FnMut(usize) -> Option<Block>,
    ) -> Option<Block> {
        if (speed - 1.0).abs() < SAME_SPEED && self.taken.is_empty() && self.ready.is_empty() {
            return make(frames);
        }
        if self.channels != channels {
            *self = Stretch {
                channels,
                tail: vec![0.0; HALF * channels],
                ..Stretch::default()
            };
        }
        while self.ready.len() < frames * channels {
            self.lay_next(speed, make);
        }
        let samples = self.ready.drain(..frames * channels).collect();
        (self.quiet_frames < WINDOW + SEARCH * 2).then_some(Block { channels, samples })
    }

    fn lay_next(&mut self, speed: f64, make: &mut dyn FnMut(usize) -> Option<Block>) {
        let channels = self.channels;
        let needed = self.place as usize + SEARCH + COMPARE_STEP + WINDOW;
        let continued = self.last.map_or(0, |last| last + WINDOW);
        let have = self.taken.len() / channels;
        if needed.max(continued) > have {
            let count = needed.max(continued) - have;
            match make(count) {
                Some(block) => {
                    self.quiet_frames = 0;
                    self.taken.extend(block.samples);
                }
                None => {
                    self.quiet_frames = self.quiet_frames.saturating_add(count);
                    self.taken.resize((have + count) * channels, 0.0);
                }
            }
        }
        let start = self.best_start();
        for frame in 0..HALF {
            // Two halves of a cosine bell always add up to one.
            let share = 0.5 - 0.5 * (std::f32::consts::PI * (frame as f32 + 0.5) / HALF as f32).cos();
            for channel in 0..channels {
                let at = frame * channels + channel;
                self.ready
                    .push(self.tail[at] + self.taken[start * channels + at] * share);
                self.tail[at] = self.taken[(start + HALF) * channels + at] * (1.0 - share);
            }
        }
        self.last = Some(start);
        self.place += HALF as f64 * speed;
        // What is before the next search is no longer needed.
        let done = (self.place as usize)
            .saturating_sub(SEARCH)
            .min(start)
            .min(self.taken.len() / channels);
        self.taken.drain(..done * channels);
        self.place -= done as f64;
        self.last = Some(start - done);
    }

    /// The start near the wanted place where the sound goes on most like it did.
    fn best_start(&self) -> usize {
        let wanted = self.place as usize;
        let Some(last) = self.last else { return wanted };
        let natural = last + HALF;
        let (first, end) = (wanted.saturating_sub(SEARCH), wanted + SEARCH);
        if (first..end).contains(&natural) {
            return natural;
        }
        let likeness = |start: usize| -> f32 {
            let (mut product, mut power) = (0.0f32, f32::MIN_POSITIVE);
            for frame in (0..HALF).step_by(COMPARE_STEP) {
                let one = self.taken[(natural + frame) * self.channels];
                let other = self.taken[(start + frame) * self.channels];
                product += one * other;
                power += other * other;
            }
            product / power.sqrt()
        };
        let coarse = (first..end).step_by(COMPARE_STEP);
        let best = coarse.max_by(|&one, &other| likeness(one).total_cmp(&likeness(other)));
        let best = best.unwrap_or(wanted);
        (best.saturating_sub(COMPARE_STEP)..best + COMPARE_STEP)
            .max_by(|&one, &other| likeness(one).total_cmp(&likeness(other)))
            .unwrap_or(best)
    }
}

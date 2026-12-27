//! Reads a stream of sound faster or slower than it is made, without clicks between two reads.
//!
//! Used by `super::{graph, converters}` and `super::effects` wherever two sides of a connection run
//! at different sample rates or a game changes the speed. Uses `crate::apple::audio::resample`.
//!
//! Main parts, in order: `Block` of samples, `RateReader`, and its unhurried `read`.

use crate::apple::audio::resample;

/// Speeds this close to 1 are read as they are.
const SAME_SPEED: f64 = 1e-9;

/// Interleaved samples of one or two channels.
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub channels: usize,
    pub samples: Vec<f32>,
}

impl Block {
    pub fn silent(channels: usize, frames: usize) -> Block {
        Block {
            channels,
            samples: vec![0.0; channels * frames],
        }
    }

    /// Left and right of one frame; a single channel is both.
    pub fn frame(&self, index: usize) -> (f32, f32) {
        let at = index * self.channels;
        (self.samples[at], self.samples[at + self.channels - 1])
    }

    /// The same sound with `channels` channels. Apple keeps only the left one when narrowing.
    pub fn with_channels(self, channels: usize) -> Block {
        if self.channels == channels {
            return self;
        }
        let samples = match channels {
            1 => self.samples.chunks_exact(self.channels).map(|frame| frame[0]).collect(),
            _ => self.samples.iter().flat_map(|&sample| [sample, sample]).collect(),
        };
        Block { channels, samples }
    }
}

/// Where reading stopped, with the frames around that place.
#[derive(Default)]
pub struct RateReader {
    channels: usize,
    kept: Vec<f32>,
    /// The next place to read, in frames from the start of `kept`.
    place: f64,
    /// Whether everything kept is silence.
    quiet: bool,
}

impl RateReader {
    /// How many made frames `read` would ask for now.
    pub fn needed(&self, frames: usize, step: f64) -> usize {
        if (step - 1.0).abs() < SAME_SPEED && self.kept.is_empty() {
            return frames;
        }
        let reach = resample::reach(step);
        let (place, have) = match self.kept.is_empty() {
            true => (reach as f64, reach),
            false => (self.place, self.kept.len() / self.channels),
        };
        let end = place + frames as f64 * step;
        (end.ceil() as usize + reach + 1).saturating_sub(have)
    }

    /// Gives `frames` frames, moving `step` made frames for each. `None` stands for silence.
    ///
    /// `make` is asked for more frames when they run out, and may answer `None` for silence too.
    pub fn read(
        &mut self,
        frames: usize,
        step: f64,
        channels: usize,
        make: &mut dyn FnMut(usize) -> Option<Block>,
    ) -> Option<Block> {
        self.read_with_lead(frames, step, channels, 0, make)
    }

    /// Reads resampled frames with `lead_output_frames` of causal filter group delay before frame 0.
    pub fn read_with_lead(
        &mut self,
        frames: usize,
        step: f64,
        channels: usize,
        lead_output_frames: usize,
        make: &mut dyn FnMut(usize) -> Option<Block>,
    ) -> Option<Block> {
        if (step - 1.0).abs() < SAME_SPEED && self.kept.is_empty() && lead_output_frames == 0 {
            return make(frames).map(|block| block.with_channels(channels));
        }
        let reach = resample::reach(step);
        if self.kept.is_empty() || self.channels != channels {
            let lead_input = (lead_output_frames as f64 * step).round() as usize;
            // Silence before the first frame, plus optional causal filter lead-in.
            self.channels = channels;
            self.kept = vec![0.0; (reach + lead_input) * channels];
            self.place = reach as f64;
            self.quiet = true;
        }
        let end = self.place + frames as f64 * step;
        let needed = end.ceil() as usize + reach + 1;
        let have = self.kept.len() / channels;
        if needed > have {
            match make(needed - have) {
                Some(block) => {
                    self.quiet = false;
                    self.kept.extend(block.with_channels(channels).samples);
                }
                None => self.kept.resize(needed * channels, 0.0),
            }
        }
        let made = (!self.quiet).then(|| self.between(frames, step));
        self.place = end;
        let done = (self.place as usize)
            .saturating_sub(reach)
            .min(self.kept.len() / channels);
        self.kept.drain(..done * channels);
        self.place -= done as f64;
        self.quiet = self.quiet || self.kept.iter().all(|&sample| sample == 0.0);
        made
    }

    fn between(&self, frames: usize, step: f64) -> Block {
        let channels = self.channels;
        let mut samples = Vec::with_capacity(frames * channels);
        for frame in 0..frames {
            let at = self.place + frame as f64 * step;
            let (left, right) = resample::read_slice(&self.kept, channels, at, step).unwrap_or_else(|| {
                // After a sudden change of speed the kept frames may not reach far enough back.
                resample::read(at, step, |index| {
                    let start = index.max(0) as usize * channels;
                    match self.kept.get(start..start + channels) {
                        Some(frame) if index >= 0 => (frame[0], frame[channels - 1]),
                        _ => (0.0, 0.0),
                    }
                })
            });
            samples.push(left);
            if channels == 2 {
                samples.push(right);
            }
        }
        Block { channels, samples }
    }

    /// Forgets the frames kept, as after a stop.
    pub fn clear(&mut self) {
        *self = RateReader::default();
    }
}

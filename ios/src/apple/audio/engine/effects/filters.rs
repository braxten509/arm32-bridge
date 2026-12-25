//! Equalizer bands: filters that raise or lower a part of the tones.
//!
//! Used by `super::Effect` for `AVAudioUnitEQ` and by `super::{echoes, reverb, distortion}` to dampen high
//! tones. The formulas are the well-known public ones of Robert Bristow-Johnson's filter cookbook;
//! measured against Apple's equalizer they agree within a hundredth.
//!
//! Main parts, in order: `Filter` (two poles, two zeros), its designs, and `Band`.

use std::f64::consts::{FRAC_1_SQRT_2, LN_2, TAU};

use super::super::rate_reader::Block;
use super::from_decibels;

/// Quieter than this a filter no longer rings.
const SILENCE: f64 = 1e-6;
/// The highest tone a filter may be set to, as a share of the sample rate.
const HIGHEST_SHARE: f64 = 0.49;
const LOWEST_TONE: f64 = 1.0;
const NARROWEST: f64 = 0.05;
const WIDEST: f64 = 5.0;

/// `AVAudioUnitEQFilterType`.
const LOW_PASS: i64 = 1;
const HIGH_PASS: i64 = 2;
const RESONANT_LOW_PASS: i64 = 3;
const RESONANT_HIGH_PASS: i64 = 4;
const BAND_PASS: i64 = 5;
const BAND_STOP: i64 = 6;
const LOW_SHELF: i64 = 7;
const HIGH_SHELF: i64 = 8;
const RESONANT_LOW_SHELF: i64 = 9;
const RESONANT_HIGH_SHELF: i64 = 10;

/// One filter with its memory for the left and the right channel.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter {
    ahead: [f64; 3],
    back: [f64; 2],
    memory: [[f64; 2]; 2],
}

impl Filter {
    /// Lets tones below `frequency` through.
    pub fn low_pass(frequency: f64, rate: f64) -> Filter {
        let mut filter = Filter::default();
        filter.design(LOW_PASS, frequency, 1.0, 0.0, rate);
        filter
    }

    /// Sets the filter up without a break in its sound.
    fn design(&mut self, kind: i64, frequency: f64, octaves: f64, decibels: f64, rate: f64) {
        let turn = TAU * (frequency / rate).clamp((LOWEST_TONE / rate).min(HIGHEST_SHARE), HIGHEST_SHARE);
        let (sine, cosine) = turn.sin_cos();
        let by_width = sine * (LN_2 / 2.0 * octaves.clamp(NARROWEST, WIDEST) * turn / sine).sinh();
        // The plain kinds have no width: as steep as goes without a bump.
        let slope = match kind {
            LOW_PASS | HIGH_PASS | LOW_SHELF | HIGH_SHELF => sine * FRAC_1_SQRT_2,
            _ => by_width,
        };
        let lift = from_decibels(decibels as f32 / 2.0) as f64;
        let edge = 2.0 * lift.sqrt() * slope;
        let (ahead, back) = match kind {
            LOW_PASS | RESONANT_LOW_PASS => {
                let side = (1.0 - cosine) / 2.0;
                ([side, 2.0 * side, side], [1.0 + slope, -2.0 * cosine, 1.0 - slope])
            }
            HIGH_PASS | RESONANT_HIGH_PASS => {
                let side = (1.0 + cosine) / 2.0;
                ([side, -2.0 * side, side], [1.0 + slope, -2.0 * cosine, 1.0 - slope])
            }
            BAND_PASS => ([slope, 0.0, -slope], [1.0 + slope, -2.0 * cosine, 1.0 - slope]),
            BAND_STOP => ([1.0, -2.0 * cosine, 1.0], [1.0 + slope, -2.0 * cosine, 1.0 - slope]),
            LOW_SHELF | RESONANT_LOW_SHELF | HIGH_SHELF | RESONANT_HIGH_SHELF => {
                // The high shelf is the low one mirrored.
                let mirror = if matches!(kind, LOW_SHELF | RESONANT_LOW_SHELF) {
                    1.0
                } else {
                    -1.0
                };
                let (more, less) = (lift + 1.0, (lift - 1.0) * mirror);
                (
                    [
                        lift * (more - less * cosine + edge),
                        2.0 * lift * (less - more * cosine),
                        lift * (more - less * cosine - edge),
                    ],
                    [
                        more + less * cosine + edge,
                        -2.0 * (less + more * cosine),
                        more + less * cosine - edge,
                    ],
                )
            }
            _ => (
                [1.0 + slope * lift, -2.0 * cosine, 1.0 - slope * lift],
                [1.0 + slope / lift, -2.0 * cosine, 1.0 - slope / lift],
            ),
        };
        self.ahead = ahead.map(|part| part / back[0]);
        self.back = [back[1] / back[0], back[2] / back[0]];
    }

    pub fn next(&mut self, channel: usize, sample: f32) -> f32 {
        let input = sample as f64;
        let memory = &mut self.memory[channel];
        let output = self.ahead[0] * input + memory[0];
        memory[0] = self.ahead[1] * input - self.back[0] * output + memory[1];
        memory[1] = self.ahead[2] * input - self.back[1] * output;
        output as f32
    }

    fn is_ringing(&self) -> bool {
        self.memory.iter().flatten().any(|part| part.abs() > SILENCE)
    }
}

/// One band of an equalizer, with Apple's first values.
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub kind: i64,
    pub frequency: f32,
    /// In octaves.
    pub width: f32,
    /// In decibels.
    pub gain: f32,
    pub bypass: bool,
    filter: Filter,
    designed: Option<(i64, f32, f32, f32, f64)>,
}

impl Default for Band {
    fn default() -> Band {
        Band {
            kind: 0,
            frequency: 40.0,
            width: 0.5,
            gain: 0.0,
            bypass: true,
            filter: Filter::default(),
            designed: None,
        }
    }
}

impl Band {
    pub fn apply(&mut self, block: &mut Block, rate: f64) {
        if self.bypass {
            return;
        }
        let wanted = (self.kind, self.frequency, self.width, self.gain, rate);
        if self.designed != Some(wanted) {
            self.designed = Some(wanted);
            self.filter.design(
                self.kind,
                self.frequency as f64,
                self.width as f64,
                self.gain as f64,
                rate,
            );
        }
        for frame in block.samples.chunks_exact_mut(block.channels) {
            for (channel, sample) in frame.iter_mut().enumerate() {
                *sample = self.filter.next(channel, *sample);
            }
        }
    }

    pub fn is_ringing(&self) -> bool {
        !self.bypass && self.filter.is_ringing()
    }

    pub fn reset(&mut self) {
        self.filter.memory = Default::default();
    }
}

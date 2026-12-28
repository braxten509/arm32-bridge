//! What the microphone heard at the rate and channels a recording wants, and how loud it was.
//!
//! Used by every listener of `super`: recorders, audio queues, units, engines and capture outputs.
//! Uses `audio::resample`.
//!
//! Main parts, in order: `Converter` and `levels`.

use crate::apple::audio::resample;

/// The level of no sound at all, in decibels below full scale.
pub const QUIETEST: f32 = -160.0;

/// Turns a stream of one channel at the microphone's rate into another shape, block by block.
pub struct Converter {
    channels: usize,
    /// Heard frames for each one made.
    step: f64,
    kept: Vec<f32>,
    /// The next place to read, in frames from the start of `kept`.
    place: f64,
}

impl Converter {
    pub fn new(rate: f64, channels: usize) -> Converter {
        let step = super::RATE / rate.max(1.0);
        let before = resample::reach(step);
        Converter {
            channels: channels.max(1),
            step,
            kept: vec![0.0; before],
            place: before as f64,
        }
    }

    /// Interleaved frames of the wanted rate; every channel carries the one microphone.
    pub fn convert(&mut self, heard: &[f32]) -> Vec<f32> {
        let channels = self.channels;
        let copy = |sample: f32| std::iter::repeat_n(sample, channels);
        if self.step == 1.0 {
            return heard.iter().flat_map(|&sample| copy(sample)).collect();
        }
        self.kept.extend_from_slice(heard);
        let reach = resample::reach(self.step);
        let have = self.kept.len();
        let mut made = Vec::new();
        while self.place + (reach as f64) < have as f64 {
            let kept = &self.kept;
            let frame = |at: isize| {
                let sample = usize::try_from(at).ok().and_then(|at| kept.get(at)).copied();
                let sample = sample.unwrap_or(0.0);
                (sample, sample)
            };
            made.extend(copy(resample::read(self.place, self.step, frame).0));
            self.place += self.step;
        }
        let old = (self.place as usize).saturating_sub(reach);
        self.kept.drain(..old.min(self.kept.len()));
        self.place -= old as f64;
        made
    }
}

/// The average and the loudest level of `samples`, in decibels below full scale.
pub fn levels(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (QUIETEST, QUIETEST);
    }
    let square: f32 = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    let loudest = samples.iter().fold(0.0f32, |most, sample| most.max(sample.abs()));
    let decibels = |value: f32| {
        if value > 0.0 {
            (20.0 * value.log10()).max(QUIETEST)
        } else {
            QUIETEST
        }
    };
    (decibels(square.sqrt()), decibels(loudest))
}

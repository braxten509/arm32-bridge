//! Keeps interpolation continuous across successive AudioConverter input callbacks.
//!
//! Used by `super` (`AudioConverterFillComplexBuffer`), which gives it each round of samples and takes
//! those at the other rate. Uses nothing else.
//!
//! Main part: `ConverterRate` with `push`, `finish` and `finished`.

#[derive(Default)]
pub(super) struct ConverterRate {
    samples: Vec<f32>,
    first: usize,
    received: usize,
    produced: usize,
    step: f64,
    ended: bool,
}

impl ConverterRate {
    pub(super) fn finished(&self) -> bool {
        self.ended
    }

    pub(super) fn push(&mut self, samples: &[f32], channels: usize, step: f64, output: &mut Vec<f32>) {
        if self.step > 0.0 && self.step != step {
            self.finish(channels, output);
            *self = Self::default();
        }
        self.step = step;
        self.received += samples.len() / channels;
        self.samples.extend_from_slice(samples);
        self.render(channels, output);
    }

    pub(super) fn finish(&mut self, channels: usize, output: &mut Vec<f32>) {
        self.ended = true;
        self.render(channels, output);
    }

    fn render(&mut self, channels: usize, output: &mut Vec<f32>) {
        if self.step <= 0.0 || !self.step.is_finite() || self.received == 0 {
            return;
        }
        let duration = self.received as f64 / self.step;
        let end = if self.ended { duration.round() } else { duration.floor() } as usize;
        while self.produced < end {
            let at = self.produced as f64 * self.step;
            let left = (at as usize).min(self.received - 1);
            let fraction = (at - left as f64) as f32;
            let right = if fraction == 0.0 { left } else { left + 1 };
            if right >= self.received && !self.ended {
                break;
            }
            let right = right.min(self.received - 1);
            for channel in 0..channels {
                let first = self.samples[(left - self.first) * channels + channel];
                let second = self.samples[(right - self.first) * channels + channel];
                output.push(first + (second - first) * fraction);
            }
            self.produced += 1;
        }
        // Keep the last frame until EOF in case the final output sample needs it.
        let keep_from = ((self.produced as f64 * self.step) as usize).min(self.received - 1);
        self.samples.drain(..(keep_from - self.first) * channels);
        self.first = keep_from;
    }
}

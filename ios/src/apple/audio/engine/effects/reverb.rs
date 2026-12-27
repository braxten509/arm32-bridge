//! The reverb effect: the many soft echoes of a room.
//!
//! Used by `super::Effect` for `AVAudioUnitReverb` and by `super::super::graph` for the room around
//! a 3D listener. The design is the public one of Manfred Schroeder: rings of different lengths side by side, then a few
//! in a row that blur them. Loudness and length were measured on Apple's effect from the outside.
//!
//! Main parts, in order: the rooms' lengths, `Ring`, `Reverb` and its rendering.

use super::super::rate_reader::Block;

/// Seconds until a room is silent, by `AVAudioUnitReverbPreset`: small, medium and large room, medium
/// and large hall, plate, medium and large chamber, cathedral, and four more rooms and halls.
const ROOM_SECONDS: [f64; 13] = [0.6, 0.9, 1.3, 1.9, 2.6, 1.5, 1.4, 2.1, 5.0, 1.5, 2.0, 2.2, 3.0];
/// Delay scale per room preset so small rooms produce early reflections much sooner than halls.
const ROOM_SCALE: [f64; 13] = [
    0.42, 0.60, 0.76, 0.90, 1.0, 0.72, 0.70, 0.88, 1.15, 0.78, 0.92, 0.96, 1.08,
];
/// How much of the high tones each round trip loses.
const DAMPING: f32 = 0.35;
/// Lengths of the rings in frames at 44,100 a second; no two share a rhythm.
const SIDE_BY_SIDE: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ROW_LENGTH: [usize; 4] = [556, 441, 341, 225];
/// The right ear's rings are a little longer, which makes the room wide.
const WIDER: usize = 23;
const DESIGN_RATE: f64 = 44_100.0;
const BLUR: f32 = 0.5;
/// A thousandth of the loudness counts as silent.
const SILENT_SHARE: f64 = 0.001;
/// Wet-bus loudness matched to Apple's matrix reverb output.
const LOUDNESS: f32 = 0.42;
const SILENCE: f32 = 1e-5;

struct Ring {
    samples: Vec<f32>,
    place: usize,
    feedback: f32,
    dampened: f32,
}

impl Ring {
    fn new(length: usize, feedback: f32) -> Ring {
        Ring {
            samples: vec![0.0; length.max(1)],
            place: 0,
            feedback,
            dampened: 0.0,
        }
    }

    fn step(&mut self, kept: f32) {
        self.samples[self.place] = kept;
        self.place = (self.place + 1) % self.samples.len();
    }

    /// Gives the echo and sends it round again, a little duller.
    fn echo(&mut self, sample: f32) -> f32 {
        let heard = self.samples[self.place];
        self.dampened = heard + (self.dampened - heard) * DAMPING;
        self.step(sample + self.dampened * self.feedback);
        heard
    }

    /// Spreads a sound over time without changing its tone.
    fn blur(&mut self, sample: f32) -> f32 {
        let heard = self.samples[self.place];
        let kept = sample + heard * BLUR;
        self.step(kept);
        heard - kept * BLUR
    }
}

pub struct Reverb {
    /// For the left and the right ear.
    echoes: [Vec<Ring>; 2],
    blurs: [Vec<Ring>; 2],
    /// Evens out loudness between rooms that ring for long and for short.
    gain: f32,
    ringing: bool,
}

impl Reverb {
    pub fn new(rate: f64, room: i64) -> Reverb {
        let preset_index = (room.max(0) as usize).min(ROOM_SECONDS.len() - 1);
        let seconds = ROOM_SECONDS[preset_index];
        let scale = ROOM_SCALE[preset_index];
        let frames = |length: usize| (length as f64 * scale * rate / DESIGN_RATE).round().max(1.0) as usize;
        let mut power = 0.0;
        let echoes = [0, WIDER].map(|wider| {
            SIDE_BY_SIDE
                .iter()
                .map(|length| {
                    let length = frames(length + wider);
                    let feedback = SILENT_SHARE.powf(length as f64 / rate / seconds) as f32;
                    power += 1.0 / (1.0 - (feedback * feedback) as f64) / 2.0;
                    Ring::new(length, feedback)
                })
                .collect()
        });
        let blurs = [0, WIDER].map(|wider| {
            ROW_LENGTH
                .iter()
                .map(|length| Ring::new(frames(length + wider), 0.0))
                .collect()
        });
        Reverb {
            echoes,
            blurs,
            gain: LOUDNESS / power.sqrt() as f32,
            ringing: false,
        }
    }

    pub fn is_ringing(&self) -> bool {
        self.ringing
    }

    pub fn render(&mut self, input: &Block) -> Block {
        let mut out = Vec::with_capacity(input.samples.len());
        let mut loudest = 0f32;
        for frame in 0..input.samples.len() / input.channels {
            let (left, right) = input.frame(frame);
            let sample = (left + right) / 2.0;
            let mut ears = [0.0; 2];
            for (ear, heard) in ears.iter_mut().enumerate() {
                let sum: f32 = self.echoes[ear].iter_mut().map(|ring| ring.echo(sample)).sum();
                *heard = self.blurs[ear].iter_mut().fold(sum, |sound, ring| ring.blur(sound)) * self.gain;
                loudest = loudest.max(heard.abs()).max(sample.abs());
            }
            match input.channels {
                1 => out.push((ears[0] + ears[1]) / 2.0),
                _ => out.extend(ears),
            }
        }
        self.ringing = loudest > SILENCE;
        Block {
            channels: input.channels,
            samples: out,
        }
    }
}

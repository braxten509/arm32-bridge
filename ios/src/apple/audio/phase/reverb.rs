//! The reverb behind PHASE's room presets: eight feeding-back delays, then four that smear.
//!
//! All memory is taken when it is made, so it runs on the sound thread. Used by `super::render`.
//! Apple does not publish its rooms; the decay times here are what each preset's name suggests.
//!
//! Main parts, in order: the preset table, `Delay`, and `Reverb`.

/// How a preset sounds.
struct Shape {
    /// Seconds until the tail is 60 decibels down.
    decay: f32,
    /// How much of the high end each turn loses, from 0 to 1.
    damping: f32,
    wet: f32,
}

const fn shape(decay: f32, damping: f32, wet: f32) -> Shape {
    Shape { decay, damping, wet }
}

/// The preset codes of `PHASEReverbPreset` with their sound.
const PRESETS: [(&[u8; 4], Shape); 12] = [
    (b"rSRm", shape(0.5, 0.45, 0.22)),
    (b"rMRm", shape(0.8, 0.42, 0.24)),
    (b"rLR1", shape(1.1, 0.40, 0.26)),
    (b"rLR2", shape(1.3, 0.35, 0.26)),
    (b"rMCh", shape(1.2, 0.30, 0.28)),
    (b"rLCh", shape(1.7, 0.30, 0.28)),
    (b"rMH1", shape(1.8, 0.35, 0.30)),
    (b"rMH2", shape(2.0, 0.30, 0.30)),
    (b"rMH3", shape(2.2, 0.25, 0.30)),
    (b"rLH1", shape(2.6, 0.30, 0.32)),
    (b"rLH2", shape(3.0, 0.28, 0.32)),
    (b"rCth", shape(4.5, 0.20, 0.34)),
];
const NO_REVERB: &[u8; 4] = b"rNon";
/// The room an unknown preset gets.
const USUAL_ROOM: usize = 1;

/// Seconds of each feeding-back delay, chosen not to share divisors.
const COMB_SECONDS: [f32; 8] = [0.0297, 0.0331, 0.0371, 0.0411, 0.0437, 0.0479, 0.0533, 0.0599];
const SMEAR_SECONDS: [f32; 4] = [0.0126, 0.0050, 0.0041, 0.0017];
/// How much later the right side's delays are, so that the two sides differ.
const SPREAD_SECONDS: f32 = 0.0005;
const SMEAR_GAIN: f32 = 0.5;

struct Delay {
    line: Vec<f32>,
    place: usize,
    filtered: f32,
    feedback: f32,
}

impl Delay {
    fn new(seconds: f32, rate: f32) -> Delay {
        Delay {
            line: vec![0.0; ((seconds * rate) as usize).max(1)],
            place: 0,
            filtered: 0.0,
            feedback: 0.0,
        }
    }

    fn turn(&mut self, input: f32) {
        self.line[self.place] = input;
        self.place = (self.place + 1) % self.line.len();
    }

    fn comb(&mut self, input: f32, damping: f32) -> f32 {
        let out = self.line[self.place];
        self.filtered = out * (1.0 - damping) + self.filtered * damping;
        self.turn(input + self.filtered * self.feedback);
        out
    }

    fn smear(&mut self, input: f32) -> f32 {
        let held = self.line[self.place];
        self.turn(input + held * SMEAR_GAIN);
        held - input * SMEAR_GAIN
    }
}

struct Side {
    combs: [Delay; 8],
    smears: [Delay; 4],
}

pub(super) struct Reverb {
    sides: [Side; 2],
    rate: f32,
    preset: isize,
    damping: f32,
    wet: f32,
}

impl Reverb {
    pub(super) fn new(rate: f32) -> Reverb {
        let sides = std::array::from_fn(|side| {
            let later = side as f32 * SPREAD_SECONDS;
            Side {
                combs: std::array::from_fn(|index| Delay::new(COMB_SECONDS[index] + later, rate)),
                smears: std::array::from_fn(|index| Delay::new(SMEAR_SECONDS[index] + later, rate)),
            }
        });
        Reverb {
            sides,
            rate,
            preset: 0,
            damping: 0.0,
            wet: 0.0,
        }
    }

    /// Sets the room for a preset code; zero and "none" switch it off.
    pub(super) fn use_preset(&mut self, preset: isize) {
        if preset == self.preset {
            return;
        }
        self.preset = preset;
        let code = (preset as u32).to_be_bytes();
        if preset == 0 || &code == NO_REVERB {
            self.wet = 0.0;
            return;
        }
        let found = PRESETS.iter().find(|(known, _)| **known == code);
        let room = found.map_or(&PRESETS[USUAL_ROOM].1, |(_, room)| room);
        self.damping = room.damping;
        self.wet = room.wet;
        let rate = self.rate;
        for side in &mut self.sides {
            for comb in &mut side.combs {
                let seconds = comb.line.len() as f32 / rate;
                comb.feedback = 10f32.powf(-3.0 * seconds / room.decay);
            }
        }
    }

    /// Adds the reverberation of the stereo `send` to `output`.
    pub(super) fn process(&mut self, send: &[f32], output: &mut [f32]) {
        if self.wet == 0.0 {
            return;
        }
        for (frame, input) in send.chunks_exact(2).enumerate() {
            for (number, side) in self.sides.iter_mut().enumerate() {
                // A tiny offset keeps a dying tail from becoming very slow numbers.
                let fed = input[number] + 1e-18;
                let mut sum = 0.0;
                for comb in &mut side.combs {
                    sum += comb.comb(fed, self.damping);
                }
                sum /= side.combs.len() as f32;
                for smear in &mut side.smears {
                    sum = smear.smear(sum);
                }
                output[frame * 2 + number] += sum * self.wet;
            }
        }
    }
}

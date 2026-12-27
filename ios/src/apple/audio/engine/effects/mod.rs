//! The sound effects a game can put between a player and a mixer.
//!
//! Used by `super::graph`, which asks an effect node for frames, and by `super::effect_objects`,
//! which changes the numbers. Uses the files of this folder and `super::rate_reader`.
//!
//! Main parts, in order: `Numbers` (an effect's named settings), `Band`, `Effect` with `render`.

mod distortion;
mod echoes;
mod filters;
mod reverb;
mod stretch;

pub use filters::Band;
pub use reverb::Reverb;

use super::rate_reader::{Block, RateReader};
use crate::apple::audio::resample;
use distortion::Distortion;
use echoes::Delay;
use stretch::Stretch;

/// Percent, as Apple's wet and dry mix is given.
const FULL_MIX: f32 = 100.0;
/// Causal FIR group delay in output frames for real-time varispeed resampling.
const VARISPEED_LEAD_FRAMES: usize = 25;
/// Overall headroom trim applied by Apple's matrix reverb when wet mix is active.
const REVERB_DRY_TRIM: f32 = 0.78;
const CENTS_PER_OCTAVE: f64 = 1200.0;
/// Two octaves up or down, Apple's furthest.
const MOST_CENTS: f64 = 2400.0;
/// Speeds outside this range would need no frames, or endless ones.
const SLOWEST: f64 = 1.0 / 32.0;
const FASTEST: f64 = 32.0;

/// Named settings of a node. There are few, so looking through a list is quickest.
#[derive(Clone, Default)]
pub struct Numbers(Vec<(&'static str, f64)>);

impl Numbers {
    pub fn new(list: &[(&'static str, f64)]) -> Numbers {
        Numbers(list.to_vec())
    }

    pub fn get(&self, name: &str) -> f64 {
        self.0
            .iter()
            .find(|(known, _)| *known == name)
            .map_or(0.0, |&(_, value)| value)
    }

    /// Changes a setting this node has. Gives whether it has it.
    pub fn set(&mut self, name: &str, value: f64) -> bool {
        match self.0.iter_mut().find(|(known, _)| *known == name) {
            Some((_, kept)) => {
                *kept = value;
                true
            }
            None => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectKind {
    Equalizer,
    Reverb,
    Delay,
    Distortion,
    Speed,
    SpeedAndPitch,
}

pub struct Effect {
    kind: EffectKind,
    pub bands: Vec<Band>,
    /// The room's kind, its sample rate, and the room itself.
    reverb: Option<(i64, f64, Box<Reverb>)>,
    delay: Delay,
    distortion: Distortion,
    speed: RateReader,
    stretch: Stretch,
}

impl Effect {
    pub fn new(kind: EffectKind, bands: usize) -> Effect {
        Effect {
            kind,
            bands: vec![Band::default(); bands],
            reverb: None,
            delay: Delay::default(),
            distortion: Distortion::default(),
            speed: RateReader::default(),
            stretch: Stretch::default(),
        }
    }

    pub fn kind(&self) -> EffectKind {
        self.kind
    }

    /// Forgets every sound still ringing.
    pub fn reset(&mut self) {
        self.bands.iter_mut().for_each(Band::reset);
        self.reverb = None;
        self.delay = Delay::default();
        self.speed.clear();
        self.stretch = Stretch::default();
    }

    /// How many frames are taken for each one given, and how many more at once at most.
    pub fn appetite(&self, numbers: &Numbers) -> (f64, usize) {
        let speed = usable_speed(numbers.get("rate"));
        match self.kind {
            _ if numbers.get("bypass") != 0.0 => (1.0, 0),
            EffectKind::Speed => (speed, resample::reach(speed) * 2 + 2),
            EffectKind::SpeedAndPitch => (speed, stretch::MOST_AT_ONCE),
            _ => (1.0, 0),
        }
    }

    /// Makes `frames` frames, taking sound from `make`. `None` is silence, in and out.
    pub fn render(
        &mut self,
        numbers: &Numbers,
        frames: usize,
        rate: f64,
        channels: usize,
        make: &mut dyn FnMut(usize) -> Option<Block>,
    ) -> Option<Block> {
        let mut plain = |count: usize| make(count).map(|block| block.with_channels(channels));
        if numbers.get("bypass") != 0.0 {
            return plain(frames);
        }
        match self.kind {
            EffectKind::Equalizer => {
                let mut block = plain(frames);
                let ringing = self.bands.iter().any(Band::is_ringing);
                if block.is_none() && ringing {
                    block = Some(Block::silent(channels, frames));
                }
                let block = block.as_mut()?;
                self.bands.iter_mut().for_each(|band| band.apply(block, rate));
                let gain = from_decibels(numbers.get("globalGain") as f32);
                block.samples.iter_mut().for_each(|sample| *sample *= gain);
                Some(std::mem::take(block))
            }
            EffectKind::Reverb => {
                let input = plain(frames);
                let room = numbers.get("preset") as i64;
                if self
                    .reverb
                    .as_ref()
                    .is_none_or(|(known, at, _)| *known != room || *at != rate)
                {
                    self.reverb = Some((room, rate, Box::new(Reverb::new(rate, room))));
                }
                let (_, _, reverb) = self.reverb.as_mut()?;
                if input.is_none() && !reverb.is_ringing() {
                    return None;
                }
                let input = input.unwrap_or_else(|| Block::silent(channels, frames));
                let wet = reverb.render(&input);
                Some(mixed_reverb(input, &wet, numbers.get("wetDryMix") as f32))
            }
            EffectKind::Delay => {
                let input = plain(frames);
                if input.is_none() && !self.delay.is_ringing() {
                    return None;
                }
                let input = input.unwrap_or_else(|| Block::silent(channels, frames));
                let wet = self.delay.render(&input, numbers, rate);
                Some(mixed(input, &wet, numbers.get("wetDryMix") as f32))
            }
            EffectKind::Distortion => {
                let input = plain(frames)?;
                let wet = self.distortion.render(&input, numbers, rate);
                Some(mixed_linear(input, &wet, numbers.get("wetDryMix") as f32))
            }
            EffectKind::Speed => {
                let step = usable_speed(numbers.get("rate"));
                self.speed
                    .read_with_lead(frames, step, channels, VARISPEED_LEAD_FRAMES, &mut plain)
            }
            EffectKind::SpeedAndPitch => {
                let speed = usable_speed(numbers.get("rate"));
                let raised = raised(numbers);
                let stretch = &mut self.stretch;
                // Read faster to sound higher, from sound made longer by as much.
                self.speed.read(frames, raised, channels, &mut |count| {
                    stretch.read(count, speed / raised, channels, &mut plain)
                })
            }
        }
    }
}

/// How many times higher a pitch setting makes tones.
fn raised(numbers: &Numbers) -> f64 {
    2f64.powf(numbers.get("pitch").clamp(-MOST_CENTS, MOST_CENTS) / CENTS_PER_OCTAVE)
}

/// Keeps a speed a game asks for within what can be made.
pub fn usable_speed(speed: f64) -> f64 {
    speed.clamp(SLOWEST, FASTEST)
}

pub fn from_decibels(decibels: f32) -> f32 {
    const DECIBELS_PER_TENFOLD: f32 = 20.0;
    /// Further than this it is silence or noise anyway, and numbers would run out.
    const MOST: f32 = 200.0;
    let decibels = if decibels.is_nan() {
        0.0
    } else {
        decibels.clamp(-MOST, MOST)
    };
    10f32.powf(decibels / DECIBELS_PER_TENFOLD)
}

/// Mixes the plain and the changed sound with equal-power crossfade.
fn mixed(mut dry: Block, wet: &Block, percent: f32) -> Block {
    let share = (percent / FULL_MIX).clamp(0.0, 1.0);
    let (wet_gain, dry_gain) = (share.sqrt(), (1.0 - share).sqrt());
    for (sample, changed) in dry.samples.iter_mut().zip(&wet.samples) {
        *sample = *sample * dry_gain + changed * wet_gain;
    }
    dry
}

/// Mixes in-phase processed effects linearly so coherent dry and wet waves do not boost by 3 dB.
fn mixed_linear(mut dry: Block, wet: &Block, percent: f32) -> Block {
    let share = (percent / FULL_MIX).clamp(0.0, 1.0);
    let dry_gain = 1.0 - share;
    for (sample, changed) in dry.samples.iter_mut().zip(&wet.samples) {
        *sample = *sample * dry_gain + changed * share;
    }
    dry
}

/// Mixes dry and reverb tails linearly with mild wet-bus headroom scaling.
fn mixed_reverb(mut dry: Block, wet: &Block, percent: f32) -> Block {
    let share = (percent / FULL_MIX).clamp(0.0, 1.0);
    let trim = 1.0 - (1.0 - REVERB_DRY_TRIM) * share;
    let dry_gain = (1.0 - share) * trim;
    let wet_gain = share * trim;
    for (sample, changed) in dry.samples.iter_mut().zip(&wet.samples) {
        *sample = *sample * dry_gain + changed * wet_gain;
    }
    dry
}

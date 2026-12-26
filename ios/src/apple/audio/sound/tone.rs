//! One steady tone whose height tells a value: what `AXLiveAudioGraph` plays.
//!
//! Used by `services::accessibility` to start, change and stop it, and by `sound::mix`.
//! Uses `sound::start` for the way out to the speaker.
//!
//! Main parts, in order: how the tone sounds, its state, `start`, `update`, `stop`, and `mix_tone`.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// The tone of value 0, and how many octaves higher value 1 is.
const LOWEST_HERTZ: f64 = 110.0;
const OCTAVES: f64 = 4.0;
const LOUDNESS: f64 = 0.2;
/// How long the tone takes to come, go, or get most of the way to a new height; no clicks are heard.
const GLIDE_SECONDS: f64 = 0.03;
const SILENCE: f64 = 1e-4;

/// The wanted value, as the bits of a number from 0 to 1.
static VALUE: AtomicU64 = AtomicU64::new(0);
/// Whether a value was told since the start: before that nothing is heard.
static IS_HEARD: AtomicBool = AtomicBool::new(false);
static IS_ON: AtomicBool = AtomicBool::new(false);

/// Where the sound thread is: the wave's angle, and the height and loudness it glides from.
struct Wave {
    angle: f64,
    hertz: f64,
    loudness: f64,
}

static WAVE: Mutex<Wave> = Mutex::new(Wave {
    angle: 0.0,
    hertz: LOWEST_HERTZ,
    loudness: 0.0,
});

pub(crate) fn start() {
    IS_HEARD.store(false, Ordering::Relaxed);
    IS_ON.store(true, Ordering::Relaxed);
    super::start();
}

pub(crate) fn update(value: f64) {
    if value.is_finite() {
        VALUE.store(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        IS_HEARD.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn stop() {
    IS_ON.store(false, Ordering::Relaxed);
}

/// Adds the tone to `out`, stereo and interleaved.
pub(super) fn mix_tone(out: &mut [f32], rate: f64) {
    let is_wanted = IS_ON.load(Ordering::Relaxed) && IS_HEARD.load(Ordering::Relaxed);
    let Some(mut wave) = super::soon_free(&WAVE) else {
        return;
    };
    if !is_wanted && wave.loudness < SILENCE {
        return;
    }
    let hertz = LOWEST_HERTZ * (f64::from_bits(VALUE.load(Ordering::Relaxed)) * OCTAVES).exp2();
    let loudness = if is_wanted { LOUDNESS } else { 0.0 };
    if wave.loudness < SILENCE {
        wave.hertz = hertz;
    }
    let step = 1.0 - (-1.0 / (GLIDE_SECONDS * rate)).exp();
    for pair in out.chunks_exact_mut(2) {
        wave.hertz += (hertz - wave.hertz) * step;
        wave.loudness += (loudness - wave.loudness) * step;
        wave.angle = (wave.angle + TAU * wave.hertz / rate) % TAU;
        let sample = (wave.angle.sin() * wave.loudness) as f32;
        pair[0] += sample;
        pair[1] += sample;
    }
}

//! Central stereo audio mixer, output device loop, and Apple sound framework registration.
//!
//! Used by `fw::register`, `loader::android` (`set_away`), `audio_queue`, `openal`, and
//! `guest32::fw::audio`. Uses `graph`, `unit_controls`, `graph_render`, `music_decode`,
//! `music_player`, `system_sounds`, `tone`, `aaudio` on Android, `audio_queue::mix`, and `openal::mix`.
//!
//! The output unit's microphone bus is in `input_unit`; a screen recording hears the mix through
//! `recording_tap`.
//!
//! Main parts, in order: submodules and crate-internal re-exports, output stream statics, public
//! mixer/device/registration functions, `four_cc()` and `wav_header()`, and the host device loop.

#[cfg(target_os = "android")]
mod aaudio;
mod graph;
mod graph_extras;
pub mod graph_render;
mod input_unit;
pub(super) mod music_decode;
mod music_meters;
mod music_player;
pub mod recording_tap;
mod system_sounds;
pub mod tone;
mod unit_controls;

#[cfg(feature = "own_tests")]
mod sound_tests;

pub use crate::apple::shared::sound_format::four_cc;
use std::io::{Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use crate::loader::symbols::Registry;

#[cfg(feature = "own_tests")]
pub use graph_render::render_input;
pub use graph_render::{pan_gains, Stream, MAX_RENDER_BYTES};
pub(super) use presentation::Presentation;
pub(crate) use unit_controls::unit_parameter_range;
mod presentation;

const DEFAULT_OUTPUT_RATE: u32 = 44100;
const SILENT_DEVICE_FRAMES: usize = 512;

pub(super) static OUT_RATE: AtomicU32 = AtomicU32::new(DEFAULT_OUTPUT_RATE);
static STARTED: AtomicBool = AtomicBool::new(false);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
/// How long the sound thread may wait for a lock, well inside the time one turn of it has.
const LONGEST_WAIT: Duration = Duration::from_millis(1);
const SHORT_WAIT: Duration = Duration::from_micros(30);

/// What the phone's open output stream really does. Nothing is known without one, as on a PC.
#[derive(Default)]
pub struct Timing {
    /// Its frames a second.
    pub rate: Option<f64>,
    /// The seconds of sound mixed at a time.
    pub block: Option<f64>,
    /// The seconds from mixing a frame until it is heard.
    pub delay: Option<f64>,
}

/// What the open output stream really does.
#[cfg(target_os = "android")]
pub fn output_timing() -> Timing {
    aaudio::timing()
}

/// What the open output stream really does.
#[cfg(not(target_os = "android"))]
pub fn output_timing() -> Timing {
    Timing::default()
}

/// Returns the active stereo output sample rate in Hz.
pub fn output_rate() -> u32 {
    OUT_RATE.load(Ordering::Relaxed)
}

/// Fills `out` (stereo, interleaved) with all playing graphs, music, system sounds, queues, OpenAL, and sound engines.
pub fn mix(out: &mut [f32], rate: u32) {
    out.fill(0.0);
    if is_interrupted() {
        return;
    }
    let frames = out.len() / 2;
    graph_render::mix_graph(out, frames, rate as f64);
    music_player::mix_music(out, frames, rate as f64);
    system_sounds::mix_system_sounds(out, frames, rate as f64);
    tone::mix_tone(out, rate as f64);
    super::audio_queue::mix(out, frames, rate as f64);
    super::openal::mix(out, frames, rate as f64);
    super::engine::mix(out, frames, rate as f64);
    super::sequencer::advance_and_mix(out, frames, rate as f64);
    super::phase::mix(out, frames, rate as f64);
    super::speaking::mix(out, frames, rate as f64);
    crate::doors::audio::mix_sample_renderers(out, frames, rate as f64);
    crate::doors::audio::mix_audio_mix_players(out, frames, rate as f64);
    crate::doors::audio::mix_streaming_audio(out, frames, rate as f64);
    if is_interrupted() {
        out.fill(0.0);
        return;
    }
    for sample in out.iter_mut() {
        // A sound gone wrong must not reach the speaker, nor may "not a number".
        *sample = if sample.is_nan() { 0.0 } else { sample.clamp(-1.0, 1.0) };
    }
    recording_tap::heard(out, rate);
}

/// Takes `lock` for the sound thread, which may wait only a moment: a game asking for the time or
/// the volume holds it far shorter than that, and giving up at once would leave a gap in the music.
fn soon_free<T>(lock: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    let begun = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if begun.elapsed() < LONGEST_WAIT => std::thread::sleep(SHORT_WAIT),
            Err(TryLockError::WouldBlock) => return None,
        }
    }
}

pub fn set_interrupted(interrupted: bool) {
    INTERRUPTED.store(interrupted, Ordering::Release);
    #[cfg(target_os = "android")]
    aaudio::wake_owner();
}

pub(super) fn is_interrupted() -> bool {
    INTERRUPTED.load(Ordering::Acquire)
}

/// Starts the single output stream once (AAudio on Android, or a timed host pull thread).
///
/// When `IOS_SOUND_FILE` is set, audio is captured to a WAV file instead of opening AAudio.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    // A test that saves the sound to a file plays nothing out loud.
    #[cfg(target_os = "android")]
    if std::env::var_os("IOS_SOUND_FILE").is_none() && aaudio::start() {
        return;
    }
    std::thread::Builder::new()
        .name("ios-sound".into())
        .spawn(silent_device)
        .expect("sound thread");
}

/// Closes Android audio output while backgrounded (`away == true`) and reopens it on return.
pub fn set_away(away: bool) {
    #[cfg(target_os = "android")]
    aaudio::set_away(away);
    let _ = away;
}

/// Registers AUGraph, AudioUnit, AudioComponent, AudioServices, and `AVAudioPlayer`.
pub fn register(registry: &mut Registry) {
    graph::register(registry);
    system_sounds::register(registry);
    music_player::register();
    super::engine::register();
}

pub(super) fn wav_header(rate: u32, data_bytes: u32) -> Vec<u8> {
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&(rate * 4).to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_bytes.to_le_bytes());
    header
}

fn silent_device() {
    let rate = OUT_RATE.load(Ordering::Relaxed);
    let mut file = std::env::var("IOS_SOUND_FILE")
        .ok()
        .and_then(|path| match std::fs::File::create(&path) {
            Ok(file) => {
                crate::log!("sound: saving to {path}");
                Some(file)
            }
            Err(error) => {
                crate::log!("sound: can't save to {path}: {error}");
                None
            }
        });
    let mut written = 0u32;
    let mut buffer = vec![0f32; SILENT_DEVICE_FRAMES * 2];
    let period = Duration::from_secs_f64(SILENT_DEVICE_FRAMES as f64 / rate as f64);
    let mut next = Instant::now();
    loop {
        mix(&mut buffer, rate);
        if let Some(file) = file.as_mut() {
            let bytes: Vec<u8> = buffer
                .iter()
                .flat_map(|sample| ((sample * 32767.0) as i16).to_le_bytes())
                .collect();
            written += bytes.len() as u32;
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.write_all(&wav_header(rate, written));
            let _ = file.seek(SeekFrom::End(0));
            let _ = file.write_all(&bytes);
        }
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

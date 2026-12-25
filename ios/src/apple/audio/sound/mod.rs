//! Central stereo audio mixer, output device loop, and Apple sound framework registration.
//!
//! Used by `fw::register`, `loader::android` (`set_away`), `audio_queue`, `openal`, and
//! `guest32::fw::audio`. Uses `graph`, `unit_controls`, `graph_render`, `music_decode`,
//! `music_player`, `system_sounds`, `aaudio` on Android, `audio_queue::mix`, and `openal::mix`.
//!
//! Main parts, in order: submodules and crate-internal re-exports, output stream statics, public
//! mixer/device/registration functions, `four_cc()` and `wav_header()`, and the host device loop.

#[cfg(target_os = "android")]
mod aaudio;
mod graph;
mod graph_extras;
mod graph_render;
pub(super) mod music_decode;
mod music_player;
mod system_sounds;
mod unit_controls;

#[cfg(test)]
mod sound_tests;

use std::io::{Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::loader::symbols::Registry;

#[cfg(test)]
pub(crate) use graph_render::render_input;
pub(crate) use graph_render::{pan_gains, Stream, MAX_RENDER_BYTES};

const DEFAULT_OUTPUT_RATE: u32 = 44100;
const SILENT_DEVICE_FRAMES: usize = 512;

pub(super) static OUT_RATE: AtomicU32 = AtomicU32::new(DEFAULT_OUTPUT_RATE);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Held while audio queues are mixed.
static QUEUE_MIXING: Mutex<()> = Mutex::new(());

/// Returns the active stereo output sample rate in Hz.
pub fn output_rate() -> u32 {
    OUT_RATE.load(Ordering::Relaxed)
}

/// Waits for the output thread to finish mixing audio queues if a mix pass is in progress.
pub fn wait_for_mix() {
    drop(QUEUE_MIXING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
}

/// Fills `out` (stereo, interleaved) with all playing graphs, music, system sounds, queues, OpenAL, and sound engines.
pub fn mix(out: &mut [f32], rate: u32) {
    out.fill(0.0);
    let frames = out.len() / 2;
    graph_render::mix_graph(out, frames, rate as f64);
    music_player::mix_music(out, frames, rate as f64);
    system_sounds::mix_system_sounds(out, frames, rate as f64);
    {
        let _mixing = QUEUE_MIXING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        super::audio_queue::mix(out, frames, rate as f64);
    }
    super::openal::mix(out, frames, rate as f64);
    super::engine::mix(out, frames, rate as f64);
    for sample in out.iter_mut() {
        // A sound gone wrong must not reach the speaker, nor may "not a number".
        *sample = if sample.is_nan() { 0.0 } else { sample.clamp(-1.0, 1.0) };
    }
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
    if std::env::var_os("IOS_SOUND_FILE").is_none() && aaudio::open() {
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
    if STARTED.load(Ordering::SeqCst) && std::env::var_os("IOS_SOUND_FILE").is_none() {
        if away {
            aaudio::close();
        } else if !aaudio::is_open() {
            aaudio::open();
        }
    }
    let _ = away;
}

/// Registers AUGraph, AudioUnit, AudioComponent, AudioServices, and `AVAudioPlayer`.
pub fn register(registry: &mut Registry) {
    graph::register(registry);
    system_sounds::register(registry);
    music_player::register();
    super::engine::register();
}

/// Formats a big-endian four-character Apple code as printable ASCII (or `?` for non-graphic bytes).
pub(crate) fn four_cc(value: u32) -> String {
    value
        .to_be_bytes()
        .iter()
        .map(|&byte| if byte.is_ascii_graphic() { byte as char } else { '?' })
        .collect()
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

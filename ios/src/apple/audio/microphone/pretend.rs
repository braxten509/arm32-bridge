//! A microphone for PC runs: a steady tone, so that everything that records runs without a phone.
//!
//! Used by `super`, never on Android, and only when the environment says `MICROPHONE=tone`. It stands where
//! the phone app does: it takes the hub's numbered "start" and "stop" and, from a clock thread of its own,
//! tells `super` what it heard, as `IosMicrophone.kt` does. The game may use it without being asked.
//!
//! Main parts, in order: `on`, `tell` and the thread that makes the tone.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{BLOCK_FRAMES, RATE};

const PITCH_HZ: f64 = 440.0;
/// The tone's peak, as a part of full scale.
const PEAK: f64 = 0.5;

/// The number of the newest wish; a thread records while its own is still the newest.
static NEWEST: AtomicU64 = AtomicU64::new(0);

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("MICROPHONE").is_ok_and(|value| value == "tone"))
}

/// Carries out "start" or "stop"; one that a newer wish overtook changes nothing.
pub(super) fn tell(command: &str, number: u64) {
    if NEWEST.fetch_max(number, Ordering::AcqRel) >= number || command != "start" {
        return;
    }
    let started = std::thread::Builder::new()
        .name("pretend-microphone".into())
        .spawn(move || record(number));
    if let Err(problem) = started {
        crate::log!("microphone: the pretend one has no thread: {problem}");
        super::phone_recording(false);
    }
}

/// Hands over a block each time one has passed, until another wish comes.
fn record(number: u64) {
    let block_time = Duration::from_secs_f64(BLOCK_FRAMES as f64 / RATE);
    let mut due = Instant::now();
    let mut heard = 0;
    super::phone_recording(true);
    while NEWEST.load(Ordering::Acquire) == number {
        due += block_time;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let samples: Vec<i16> = (heard..heard + BLOCK_FRAMES)
            .map(|frame| {
                let turns = frame as f64 * PITCH_HZ / RATE;
                ((turns * TAU).sin() * PEAK * f64::from(i16::MAX)) as i16
            })
            .collect();
        heard += BLOCK_FRAMES;
        super::phone_heard(&samples);
    }
}

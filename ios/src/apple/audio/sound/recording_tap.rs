//! A copy of all the game plays through the mixer, for recording the screen.
//!
//! Used by `super::mix`, which hands over what goes to the speaker, and by `media::screen_recording`, which
//! takes it. Only the game's own sound passes here.
//!
//! The sound thread never waits: what it can't hand over at once is left out. Nothing is held or copied
//! while nobody records.
//!
//! Main parts, in order: what is held, `start`, `stop`, `heard` and `take`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

/// How many recordings listen.
static LISTENING: AtomicU32 = AtomicU32::new(0);
/// Stereo samples not yet taken, and their rate.
static HELD: Mutex<(VecDeque<f32>, u32)> = Mutex::new((VecDeque::new(), 0));
/// Seconds held for a taker that comes late.
const MOST_SECONDS: usize = 2;

fn held() -> std::sync::MutexGuard<'static, (VecDeque<f32>, u32)> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn start() {
    if LISTENING.fetch_add(1, Ordering::SeqCst) == 0 {
        let mut held = held();
        held.0.clear();
        held.0.reserve(super::output_rate() as usize * 2 * MOST_SECONDS);
    }
}

pub fn stop() {
    if LISTENING.fetch_sub(1, Ordering::SeqCst) == 1 {
        let mut held = held();
        held.0 = VecDeque::new();
    }
}

pub(super) fn heard(out: &[f32], rate: u32) {
    if LISTENING.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Ok(mut held) = HELD.try_lock() else {
        return;
    };
    held.1 = rate;
    let most = rate as usize * 2 * MOST_SECONDS;
    let extra = (held.0.len() + out.len()).saturating_sub(most);
    let gone = extra.min(held.0.len());
    held.0.drain(..gone);
    held.0.extend(out.iter().copied());
}

/// What was played since the last call, interleaved stereo, and its rate.
pub fn take() -> (Vec<f32>, u32) {
    let mut held = held();
    let rate = held.1;
    (held.0.drain(..).collect(), rate)
}

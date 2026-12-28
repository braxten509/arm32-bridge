//! The sound of the texts being spoken, mixed into the game's output, and when each thing in it happens.
//!
//! Used by `super::synthesizer`, which starts, holds and ends a text, by `super` for the sound the phone
//! makes, and by `audio::sound`, which calls `mix`. Uses the run loop to tell what happened.
//!
//! The phone makes a text's sound faster than it is spoken, so it is kept here and played from here.
//! Its pauses, holding it, muting and the game going into the background then work as for any sound.
//!
//! Main parts, in order: a text's sound, what happens to it, adding what the phone makes, and mixing.

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::run_loop;

/// Something a text's sound has come to.
#[derive(Clone, Copy)]
pub(super) enum Happened {
    Started,
    /// Where the word now spoken stands, as the phone counts it: start and length in UTF-16 units.
    Word(usize, usize),
    /// Held at the word it was asked to stop before.
    Held,
    /// Ended at the word it was asked to stop before.
    Cut,
    Finished,
    /// The wait after it is over.
    Gone,
}

/// The sound of one text.
#[derive(Default)]
pub(super) struct Sound {
    pub job: u64,
    /// Its turn has come.
    pub active: bool,
    pub held: bool,
    pub hold_at_word: bool,
    pub cut_at_word: bool,
    pub volume: f32,
    pub delay_before: f64,
    pub delay_after: f64,
    samples: Vec<f32>,
    rate: f64,
    position: f64,
    /// Words to come: the frame each starts at, where it starts in the text and how long it is.
    words: Vec<(u64, usize, usize)>,
    next_word: usize,
    complete: bool,
    started: bool,
    finished: bool,
}

static SOUNDS: Mutex<Vec<Sound>> = Mutex::new(Vec::new());

fn sounds() -> MutexGuard<'static, Vec<Sound>> {
    SOUNDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Takes in a text that will be spoken when it is made active.
pub(super) fn add(sound: Sound) {
    sounds().push(sound);
}

pub(super) fn remove(job: u64) {
    sounds().retain(|sound| sound.job != job);
}

/// Does `work` on a text's sound.
pub(super) fn with<Output>(job: u64, work: impl FnOnce(&mut Sound) -> Output) -> Option<Output> {
    sounds().iter_mut().find(|sound| sound.job == job).map(work)
}

impl Sound {
    /// A text that waits for its turn, with its loudness and the pauses before and after it.
    pub(super) fn new(job: u64, volume: f32, delay_before: f64, delay_after: f64) -> Sound {
        Sound {
            job,
            volume,
            delay_before,
            delay_after,
            ..Sound::default()
        }
    }

    /// Whether all its sound has been played.
    pub(super) fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether a word may still start, to hold or end at.
    pub(super) fn has_words_ahead(&self) -> bool {
        self.next_word < self.words.len() || !self.complete
    }
}

/// More of a text's sound, `rate` frames a second.
pub(super) fn sound(job: u64, rate: f64, samples: &[f32]) {
    with(job, |sound| {
        sound.rate = rate;
        sound.samples.extend_from_slice(samples);
    });
}

/// A word starts at `frame`.
pub(super) fn word(job: u64, frame: u64, start: usize, end: usize) {
    with(job, |sound| {
        sound.words.push((frame, start, end.saturating_sub(start)));
    });
}

/// The phone has made all it will.
pub(super) fn done(job: u64) {
    with(job, |sound| sound.complete = true);
}

/// Adds `frames` stereo frames of one text at `rate`, noting what happens on the way.
fn play(sound: &mut Sound, out: &mut [f32], frames: usize, rate: f64, happened: &mut Vec<(u64, Happened)>) {
    let mut first = 0;
    if sound.delay_before > 0.0 {
        first = ((sound.delay_before * rate).ceil() as usize).min(frames);
        sound.delay_before -= first as f64 / rate;
        if sound.delay_before > 0.0 {
            return;
        }
    }
    if !sound.started {
        if sound.samples.is_empty() && !sound.complete {
            return;
        }
        sound.started = true;
        happened.push((sound.job, Happened::Started));
    }
    let step = if sound.rate > 0.0 { sound.rate / rate } else { 1.0 };
    let length = sound.samples.len() as f64;
    let mut frame = first;
    while frame < frames {
        while let Some(&(at, start, size)) = sound.words.get(sound.next_word) {
            if at as f64 > sound.position || sound.position >= length {
                break;
            }
            // The first word is where it starts, not a place to stop before.
            let can_stop = sound.position > 0.0;
            if sound.cut_at_word && can_stop {
                sound.held = true;
                happened.push((sound.job, Happened::Cut));
                return;
            }
            if sound.hold_at_word && can_stop {
                sound.hold_at_word = false;
                sound.held = true;
                // As on an iPhone, the word it stops before is still told.
                sound.next_word += 1;
                happened.push((sound.job, Happened::Held));
                happened.push((sound.job, Happened::Word(start, size)));
                return;
            }
            sound.next_word += 1;
            happened.push((sound.job, Happened::Word(start, size)));
        }
        if sound.position >= length {
            break;
        }
        let index = sound.position as usize;
        let part = (sound.position - index as f64) as f32;
        let here = sound.samples[index];
        let next = sound.samples.get(index + 1).copied().unwrap_or(here);
        let value = (here + (next - here) * part) * sound.volume;
        out[frame * 2] += value;
        out[frame * 2 + 1] += value;
        sound.position += step;
        frame += 1;
    }
    if sound.position >= length && sound.complete {
        if !sound.finished {
            sound.finished = true;
            happened.push((sound.job, Happened::Finished));
        }
        sound.delay_after -= (frames - frame) as f64 / rate;
        if sound.delay_after <= 0.0 {
            happened.push((sound.job, Happened::Gone));
            sound.active = false;
        }
    }
}

/// Adds the speech to the sound thread's `frames` stereo frames at `rate`.
pub(in crate::apple::audio) fn mix(out: &mut [f32], frames: usize, rate: f64) {
    if rate <= 0.0 {
        return;
    }
    let mut happened = Vec::new();
    {
        // Never waited for: a turn is rather missed than the whole sound held up.
        let Ok(mut sounds) = SOUNDS.try_lock() else {
            return;
        };
        for sound in sounds.iter_mut().filter(|sound| sound.active && !sound.held) {
            play(sound, out, frames, rate, &mut happened);
        }
    }
    if !happened.is_empty() {
        run_loop::later::later(move || super::synthesizer::happened(&happened));
    }
}

//! `AVSpeechSynthesizer`: a queue of utterances spoken one after another, and what its delegate hears.
//!
//! Used by `super`. Uses `super::{utterances, voices, playing, writing}`, the run loop, on which the
//! delegate is told, and `shared::counted`, which keeps an utterance until it has been spoken.
//!
//! A synthesizer is kept while it has something to say. As on an iPhone it is speaking and paused only
//! once the delegate could be told so, and where there is no phone each text ends as soon as it starts.
//!
//! Main parts, in order: what is being said, `register`, taking a text in, holding, going on and stopping,
//! and what happens while the sound plays or a text is written.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::playing::{self, Happened, Sound};
use super::utterances::{self, Spoken};
use super::{voices, writing};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
/// `AVSpeechBoundaryImmediate`; the other boundary is the end of a word.
const IMMEDIATE: isize = 0;
const STARTED: &str = "speechSynthesizer:didStartSpeechUtterance:";
const FINISHED: &str = "speechSynthesizer:didFinishSpeechUtterance:";
const PAUSED: &str = "speechSynthesizer:didPauseSpeechUtterance:";
const CONTINUED: &str = "speechSynthesizer:didContinueSpeechUtterance:";
const CANCELLED: &str = "speechSynthesizer:didCancelSpeechUtterance:";
const WORD: &str = "speechSynthesizer:willSpeakRangeOfSpeechString:utterance:";

/// An utterance that waits or is under way.
struct Item {
    utterance: Id,
    job: u64,
}

/// A synthesizer that has something to say.
struct Speaker {
    synthesizer: Id,
    /// The first is under way, unless the last one's wait is not over.
    queue: Vec<Item>,
    /// The text that has ended and whose wait after it still runs.
    resting: Option<u64>,
    /// The first has started to be heard.
    speaking: bool,
    paused: bool,
    /// Goings on that were asked for and not told yet.
    continuing: usize,
}

static SPEAKERS: Mutex<Vec<Speaker>> = Mutex::new(Vec::new());

fn speakers() -> MutexGuard<'static, Vec<Speaker>> {
    SPEAKERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Does `work` on what `synthesizer` has to say.
fn with<Output>(synthesizer: Id, work: impl FnOnce(&mut Speaker) -> Output) -> Option<Output> {
    speakers()
        .iter_mut()
        .find(|speaker| speaker.synthesizer == synthesizer)
        .map(work)
}

/// The next number a text is known by, here and on the phone.
pub(super) fn next_job() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn register() {
    let class = define_class("AVSpeechSynthesizer", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isSpeaking", is_speaking as usize),
            ("isPaused", is_paused as usize),
            ("speakUtterance:", speak as usize),
            ("stopSpeakingAtBoundary:", stop as usize),
            ("pauseSpeakingAtBoundary:", pause as usize),
            ("continueSpeaking", go_on as usize),
            ("usesApplicationAudioSession", uses_session as usize),
            ("setUsesApplicationAudioSession:", set_uses_session as usize),
            ("writeUtterance:toBufferCallback:", writing::write as usize),
            (
                "writeUtterance:toBufferCallback:toMarkerCallback:",
                writing::write_marked as usize,
            ),
        ],
    );
    sweeper::sweep_releasing_class(class, |_| {});
    sweeper::sweep_releasing_class(runtime::class_named("AVSpeechUtterance"), |_| {});
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(uses_session, set_uses_session, "speechSession", bool, true);

/// Tells the delegate of `synthesizer`, if it wants to know. Only on the main thread, with no lock held.
fn tell(synthesizer: Id, message: &str, utterance: Id) {
    let listener = delegate(synthesizer, 0);
    if listener != 0 && runtime::responds(listener, message) {
        runtime::send(listener, message, &[synthesizer, utterance]);
    }
}

/// Tells which part of the utterance is spoken next. As `tell`.
fn tell_word(synthesizer: Id, utterance: Id, start: usize, length: usize) {
    let listener = delegate(synthesizer, 0);
    if listener != 0 && runtime::responds(listener, WORD) {
        let (start, length) = with_punctuation(utterance, start, length);
        runtime::send(listener, WORD, &[synthesizer, start, length, utterance]);
    }
}

/// Does `work` on the main thread later, keeping the synthesizer and the utterance until then.
fn later(synthesizer: Id, utterance: Id, work: impl FnOnce(Id, Id) + Send + 'static) {
    let (synthesizer, utterance) = (counted::retain(synthesizer), counted::retain(utterance));
    run_loop::later::later(move || {
        work(synthesizer, utterance);
        counted::release(utterance);
        counted::release(synthesizer);
    });
}

/// A word's range with the punctuation right after it, as an iPhone counts it.
fn with_punctuation(utterance: Id, start: usize, length: usize) -> (usize, usize) {
    let text: Vec<u16> = utterances::text_of(utterance).encode_utf16().collect();
    let is_mark = |unit: u16| {
        char::from_u32(u32::from(unit)).is_some_and(|letter| {
            letter.is_ascii_punctuation() || matches!(letter, '…' | '。' | '、' | '！' | '？' | '”' | '’')
        })
    };
    let mut end = (start + length).min(text.len());
    while end < text.len() && is_mark(text[end]) {
        end += 1;
    }
    (start, end.saturating_sub(start))
}

/// Puts an utterance at the end of the queue. False when it waits there already, which raises.
pub(super) fn take_in(synthesizer: Id, utterance: Id, job: u64) -> bool {
    let waiting = with(synthesizer, |speaker| {
        speaker.queue.iter().any(|item| item.utterance == utterance)
    });
    if waiting == Some(true) {
        let reason = "An AVSpeechUtterance shall not be enqueued twice".to_string();
        collections::raise_named("AVSpeechSynthesizer", reason);
        return false;
    }
    let item = Item {
        utterance: counted::retain(utterance),
        job,
    };
    let is_new = {
        let mut speakers = speakers();
        match speakers.iter_mut().find(|speaker| speaker.synthesizer == synthesizer) {
            Some(speaker) => {
                speaker.queue.push(item);
                false
            }
            None => {
                speakers.push(Speaker {
                    synthesizer,
                    queue: vec![item],
                    resting: None,
                    speaking: false,
                    paused: false,
                    continuing: 0,
                });
                true
            }
        }
    };
    if is_new {
        counted::retain(synthesizer);
    }
    true
}

/// Starts `job` if it is the one whose turn it is now.
pub(super) fn start(synthesizer: Id, job: u64) {
    let is_next = with(synthesizer, |speaker| {
        speaker.resting.is_none() && speaker.queue.first().map(|item| item.job) == Some(job)
    });
    if is_next != Some(true) {
        return;
    }
    if writing::is_written(job) {
        run_loop::later::later(move || write_out(job));
    } else if super::has_phone() {
        playing::with(job, |sound| sound.active = true);
    } else {
        // No phone to speak: the text ends as soon as it starts.
        run_loop::later::later(move || {
            happened(&[(job, Happened::Started)]);
            happened(&[(job, Happened::Finished), (job, Happened::Gone)]);
        });
    }
}

/// Asks the phone for the sound of a text; nothing is asked for a text without words.
pub(super) fn ask_for_sound(job: u64, utterance: Id, spoken: &Spoken) -> bool {
    if spoken.text.trim().is_empty() {
        return false;
    }
    let voice = property_get(utterance, "voice").unwrap_or(0) as Id;
    let (name, language) = voices::chosen(voice);
    let (job, rate, pitch) = (job.to_string(), spoken.rate.to_string(), spoken.pitch.to_string());
    let sounds = spoken.sounds.join("\u{1e}");
    super::tell("say", &[&job, &language, &name, &rate, &pitch, &sounds, &spoken.text]);
    true
}

extern "C" fn speak(this: Id, _: Sel, utterance: Id) {
    if utterance == 0 {
        return;
    }
    let job = next_job();
    if !super::has_phone() {
        if take_in(this, utterance, job) {
            start(this, job);
        }
        return;
    }
    let spoken = utterances::spoken(utterance);
    if !take_in(this, utterance, job) {
        return;
    }
    playing::add(Sound::new(job, spoken.volume, spoken.delay_before, spoken.delay_after));
    start(this, job);
    if !ask_for_sound(job, utterance, &spoken) {
        playing::done(job);
    }
    crate::apple::audio::sound::start();
}

extern "C" fn is_speaking(this: Id, _: Sel) -> bool {
    with(this, |speaker| speaker.speaking) == Some(true)
}

extern "C" fn is_paused(this: Id, _: Sel) -> bool {
    with(this, |speaker| speaker.paused) == Some(true)
}

/// The job and utterance under way; a written text cannot be held.
fn under_way(synthesizer: Id) -> Option<(u64, Id)> {
    let first = with(synthesizer, |speaker| {
        speaker.queue.first().map(|item| (item.job, item.utterance))
    });
    first.flatten().filter(|&(job, _)| !writing::is_written(job))
}

extern "C" fn pause(this: Id, _: Sel, boundary: isize) -> bool {
    let Some((job, utterance)) = under_way(this) else {
        return false;
    };
    let held_now = playing::with(job, |sound| {
        if !sound.held {
            let now = boundary == IMMEDIATE || !sound.has_words_ahead();
            sound.held = now;
            sound.hold_at_word = !now;
        }
        sound.held
    });
    match held_now {
        // The delegate hears it when the word comes.
        Some(false) => true,
        Some(true) => {
            later(this, utterance, move |synthesizer, utterance| {
                // Gone on again meanwhile, it is told and stays as it is.
                let held = playing::with(job, |sound| sound.held) == Some(true);
                with(synthesizer, |speaker| speaker.paused = held);
                tell(synthesizer, PAUSED, utterance);
            });
            true
        }
        None => false,
    }
}

extern "C" fn go_on(this: Id, _: Sel) -> bool {
    let Some((job, utterance)) = under_way(this) else {
        return false;
    };
    let was_held = playing::with(job, |sound| {
        let was = sound.held || sound.hold_at_word;
        sound.held = false;
        sound.hold_at_word = false;
        was
    }) == Some(true);
    let goes_on = with(this, |speaker| {
        let goes_on = was_held || speaker.paused || speaker.continuing > 0;
        if goes_on {
            speaker.paused = false;
            speaker.continuing += 1;
        }
        goes_on
    });
    if goes_on != Some(true) {
        return false;
    }
    later(this, utterance, |synthesizer, utterance| {
        with(synthesizer, |speaker| {
            speaker.continuing = speaker.continuing.saturating_sub(1)
        });
        tell(synthesizer, CONTINUED, utterance);
    });
    true
}

/// Ends everything `synthesizer` has to say. As on an iPhone only the text under way is told of: as
/// finished when it was being heard, as cancelled when it was not yet.
fn cancel(synthesizer: Id) -> bool {
    let speaker = {
        let mut speakers = speakers();
        let Some(place) = speakers.iter().position(|speaker| speaker.synthesizer == synthesizer) else {
            return false;
        };
        speakers.remove(place)
    };
    if let Some(job) = speaker.resting {
        playing::remove(job);
    }
    for item in &speaker.queue {
        playing::remove(item.job);
        writing::forget(item.job);
        if super::has_phone() {
            super::tell("drop", &[&item.job.to_string()]);
        }
    }
    let had_more = !speaker.queue.is_empty();
    if let Some(first) = speaker.queue.first() {
        let message = if speaker.speaking { FINISHED } else { CANCELLED };
        later(synthesizer, first.utterance, move |synthesizer, utterance| {
            tell(synthesizer, message, utterance);
        });
    }
    speaker.queue.iter().for_each(|item| counted::release(item.utterance));
    counted::release(synthesizer);
    had_more
}

extern "C" fn stop(this: Id, _: Sel, boundary: isize) -> bool {
    if boundary != IMMEDIATE {
        let speaking = with(this, |speaker| speaker.speaking) == Some(true);
        let waits_for_word = under_way(this).filter(|_| speaking).and_then(|(job, _)| {
            playing::with(job, |sound| {
                sound.cut_at_word = sound.has_words_ahead() && !sound.is_finished();
                sound.cut_at_word
            })
        });
        // Held, it stays so: the word it waits for comes once it goes on.
        if waits_for_word == Some(true) {
            return true;
        }
    }
    cancel(this)
}

/// The synthesizer and utterance of the text under way, when that is `job`.
fn owner_of(job: u64) -> Option<(Id, Id)> {
    speakers().iter().find_map(|speaker| {
        let item = speaker
            .queue
            .first()
            .filter(|item| item.job == job && speaker.resting.is_none())?;
        Some((speaker.synthesizer, item.utterance))
    })
}

/// The text under way has ended. It leaves the queue before the delegate hears, so that the delegate
/// may hand it in again; the wait after it is counted apart.
fn finish(job: u64) {
    let Some((synthesizer, utterance)) = owner_of(job) else {
        return;
    };
    with(synthesizer, |speaker| {
        speaker.queue.remove(0);
        speaker.resting = Some(job);
        speaker.speaking = false;
        speaker.paused = false;
    });
    counted::retain(synthesizer);
    tell(synthesizer, FINISHED, utterance);
    counted::release(utterance);
    counted::release(synthesizer);
}

/// The wait after a text is over: the next one's turn comes.
fn move_on(job: u64) {
    let (synthesizer, next) = {
        let mut speakers = speakers();
        let Some(place) = speakers.iter().position(|speaker| speaker.resting == Some(job)) else {
            return;
        };
        let speaker = &mut speakers[place];
        speaker.resting = None;
        let synthesizer = speaker.synthesizer;
        let next = speaker.queue.first().map(|item| item.job);
        if next.is_none() {
            speakers.remove(place);
        }
        (synthesizer, next)
    };
    playing::remove(job);
    match next {
        Some(next) => start(synthesizer, next),
        None => counted::release(synthesizer),
    }
}

/// What the sound thread came to, told on the main thread.
pub(super) fn happened(list: &[(u64, Happened)]) {
    for &(job, what) in list {
        match what {
            Happened::Finished => finish(job),
            Happened::Gone => move_on(job),
            _ => {
                // Stopped meanwhile.
                let Some((synthesizer, utterance)) = owner_of(job) else {
                    continue;
                };
                match what {
                    Happened::Started => {
                        with(synthesizer, |speaker| speaker.speaking = true);
                        tell(synthesizer, STARTED, utterance);
                    }
                    Happened::Word(start, length) => tell_word(synthesizer, utterance, start, length),
                    Happened::Held => {
                        with(synthesizer, |speaker| speaker.paused = true);
                        tell(synthesizer, PAUSED, utterance);
                    }
                    _ => {
                        cancel(synthesizer);
                    }
                }
            }
        }
    }
}

/// Hands a written text to its game once it is made and its turn has come. Only on the main thread.
pub(super) fn write_out(job: u64) {
    let Some((synthesizer, utterance)) = owner_of(job) else {
        return;
    };
    let Some(text) = writing::take_made(job) else {
        return;
    };
    counted::retain(synthesizer);
    counted::retain(utterance);
    tell(synthesizer, STARTED, utterance);
    // A stop from inside one of the game's blocks ends the handing over.
    writing::hand_over(
        text,
        || owner_of(job).is_some(),
        |start, length| tell_word(synthesizer, utterance, start, length),
    );
    finish(job);
    move_on(job);
    counted::release(utterance);
    counted::release(synthesizer);
}

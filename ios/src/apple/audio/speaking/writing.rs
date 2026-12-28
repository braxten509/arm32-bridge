//! `writeUtterance:toBufferCallback:`: a text's sound handed to the game instead of being heard.
//!
//! Used by `super::synthesizer`, which registers the methods, queues the text and hands it over, and by
//! `super` for the sound the phone makes. Uses `audio::engine` for Apple's buffers.
//!
//! As on an iPhone the buffers come on the main thread, at 22050 frames a second, ending with an empty
//! one. Where there is no phone only the empty one comes.
//!
//! Main parts, in order: the texts being written, the two methods, what the phone tells, and handing over.

use std::sync::{Mutex, MutexGuard};

use super::{synthesizer, utterances};
use crate::apple::audio::engine::{buffers, formats};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Frames a buffer handed to the game holds.
const BUFFER_FRAMES: usize = 4096;
/// The rate of the buffers.
const RATE: f64 = 22_050.0;

/// A text being written. Its blocks are let go of with it.
pub(super) struct Written {
    job: u64,
    /// The game's blocks, copied: for buffers, and for markers or 0.
    buffer_block: usize,
    marker_block: usize,
    /// The rate the phone made the sound at.
    rate: f64,
    samples: Vec<f32>,
    /// Frame, start and length of each word.
    words: Vec<(u64, usize, usize)>,
    /// All its sound is there.
    made: bool,
}

impl Drop for Written {
    fn drop(&mut self) {
        for block in [self.buffer_block, self.marker_block] {
            if block != 0 {
                block_release(block as *mut BlockHeader);
            }
        }
    }
}

static WRITTEN: Mutex<Vec<Written>> = Mutex::new(Vec::new());

fn written() -> MutexGuard<'static, Vec<Written>> {
    WRITTEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn copied(block: usize) -> usize {
    match block {
        0 => 0,
        block => block_copy(block as *mut BlockHeader) as usize,
    }
}

pub(super) extern "C" fn write(this: Id, selector: Sel, utterance: Id, buffer_block: usize) {
    write_marked(this, selector, utterance, buffer_block, 0);
}

pub(super) extern "C" fn write_marked(this: Id, _: Sel, utterance: Id, buffer_block: usize, marker_block: usize) {
    if buffer_block == 0 || utterance == 0 {
        return;
    }
    let job = synthesizer::next_job();
    let phone = super::has_phone();
    written().push(Written {
        job,
        buffer_block: copied(buffer_block),
        marker_block: copied(marker_block),
        rate: RATE,
        samples: Vec::new(),
        words: Vec::new(),
        made: !phone,
    });
    if !synthesizer::take_in(this, utterance, job) {
        forget(job);
        return;
    }
    if phone && !synthesizer::ask_for_sound(job, utterance, &utterances::spoken(utterance)) {
        done(job);
    }
    synthesizer::start(this, job);
}

/// Does `work` on a text being written; false when `job` is not one.
fn with(job: u64, work: impl FnOnce(&mut Written)) -> bool {
    let mut written = written();
    written.iter_mut().find(|text| text.job == job).map(work).is_some()
}

pub(super) fn is_written(job: u64) -> bool {
    with(job, |_| {})
}

/// Lets go of a text that will not be handed over.
pub(super) fn forget(job: u64) {
    let gone: Vec<Written> = {
        let mut written = written();
        let place = written.iter().position(|text| text.job == job);
        place.map(|place| written.remove(place)).into_iter().collect()
    };
    drop(gone);
}

/// More sound of a text; false when it is not one being written.
pub(super) fn sound(job: u64, rate: f64, samples: &[f32]) -> bool {
    with(job, |text| {
        text.rate = rate;
        text.samples.extend_from_slice(samples);
    })
}

/// A word of a text; false when it is not one being written.
pub(super) fn word(job: u64, frame: u64, start: usize, end: usize) -> bool {
    with(job, |text| text.words.push((frame, start, end.saturating_sub(start))))
}

/// The text is made. False when it is not one being written.
pub(super) fn done(job: u64) -> bool {
    let ours = with(job, |text| text.made = true);
    if ours {
        run_loop::later::later(move || synthesizer::write_out(job));
    }
    ours
}

/// Takes a text whose sound is all there.
pub(super) fn take_made(job: u64) -> Option<Written> {
    let mut written = written();
    let place = written.iter().position(|text| text.job == job && text.made)?;
    Some(written.remove(place))
}

fn call(block: usize, argument: usize) {
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    let invoke: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(invoke) };
    invoke(block, argument);
}

/// The sound at the buffers' rate.
fn at_buffer_rate(samples: &[f32], rate: f64) -> Vec<f32> {
    let step = rate / RATE;
    let count = (samples.len() as f64 / step) as usize;
    (0..count)
        .map(|frame| {
            let position = frame as f64 * step;
            let index = position as usize;
            let here = samples.get(index).copied().unwrap_or(0.0);
            let next = samples.get(index + 1).copied().unwrap_or(here);
            here + (next - here) * (position - index as f64) as f32
        })
        .collect()
}

/// Gives the game its markers and buffers, telling each word after the buffer it starts in, as long
/// as `goes_on` answers yes.
pub(super) fn hand_over(text: Written, goes_on: impl Fn() -> bool, tell_word: impl Fn(usize, usize)) {
    let scale = if text.rate > 0.0 { RATE / text.rate } else { 1.0 };
    let words: Vec<(u64, usize, usize)> = text
        .words
        .iter()
        .map(|&(frame, start, length)| ((frame as f64 * scale) as u64, start, length))
        .collect();
    if text.marker_block != 0 && !words.is_empty() {
        let class = runtime::class_named("AVSpeechSynthesisMarker");
        let markers: Vec<Id> = words
            .iter()
            .map(|&(frame, start, length)| {
                let marker = runtime::send(class, "alloc", &[]);
                // The place in the sound is counted in bytes of 4 for each frame.
                let offset = frame as usize * 4;
                let marker = runtime::send(
                    marker,
                    "initWithWordRange:atByteSampleOffset:",
                    &[start, length, offset],
                );
                counted::autorelease(marker)
            })
            .collect();
        call(text.marker_block, collections::array_autoreleased(&markers));
    }
    let format = formats::make_format(formats::standard(RATE, 1));
    let mut next_word = 0;
    let mut frames = 0;
    for chunk in at_buffer_rate(&text.samples, text.rate).chunks(BUFFER_FRAMES) {
        if !goes_on() {
            return;
        }
        call(text.buffer_block, buffers::make_buffer(format, 1, chunk));
        frames += chunk.len() as u64;
        while let Some(&(_, start, length)) = words.get(next_word).filter(|word| word.0 < frames) {
            next_word += 1;
            tell_word(start, length);
        }
    }
    for &(_, start, length) in words.iter().skip(next_word) {
        tell_word(start, length);
    }
    if goes_on() {
        call(text.buffer_block, buffers::make_buffer(format, 1, &[]));
    }
}

//! The sound a recognition request is given: the game's buffers, or a file, as the phone's recognizer wants it.
//!
//! Used by `super::tasks`, by the game through `SFSpeechAudioBufferRecognitionRequest`, and by `media` for
//! sample buffers (`append`). Uses `audio::engine` for the buffers and `audio::sound` to read files.
//!
//! The recognizer takes one channel of 16 bits at 16 kHz. What the game appends before the task starts is
//! kept for it. A file is read only as fast as the recognizer takes it, and only while its task goes on.
//!
//! Main parts, in order: converting, what a request holds, `register`, appending and ending, attaching a
//! task, and files.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use super::{tasks, SERVICE};
use crate::apple::audio::engine::{buffers, formats};
use crate::apple::audio::sound::music_decode::{self, Source};
use crate::apple::core_data::collections;
use crate::apple::services::phone_services;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const RATE: f64 = 16_000.0;
/// Rates that sound can have; others would make no sound or no end of it.
const SOUND_RATES: RangeInclusive<f64> = 1_000.0..=768_000.0;
/// Frames one piece of sound may become: a minute.
const MOST_FRAMES_OUT: usize = 16_000 * 60;
/// What a request keeps before its task starts: a minute.
const MOST_KEPT: usize = 16_000 * 2 * 60;
/// Bytes of a file's sound sent at a time.
const FILE_CHUNK: usize = 32_000;
/// Pieces of a file the phone may have waiting at once.
const MOST_AHEAD: usize = 8;
/// How long the reader of a file looks whether its task still goes on, and after how many such looks
/// without a piece taken it gives up.
const LOOK: Duration = Duration::from_millis(200);
const MOST_LOOKS: usize = 300;

/// Brings sound of any rate to the recognizer's.
#[derive(Default)]
struct Resampler {
    /// Where the next frame out lies, in frames in, from the start of the next piece.
    place: f64,
    last: f32,
}

impl Resampler {
    fn convert(&mut self, samples: &[f32], rate: f64, out: &mut Vec<u8>) {
        if samples.is_empty() || !SOUND_RATES.contains(&rate) {
            return;
        }
        let step = rate / RATE;
        let at = |index: isize, last: f32| {
            usize::try_from(index).map_or(last, |index| samples[index.min(samples.len() - 1)])
        };
        let mut made = 0;
        while self.place < samples.len() as f64 - 1.0 && made < MOST_FRAMES_OUT {
            let index = self.place.floor();
            let part = (self.place - index) as f32;
            let here = at(index as isize, self.last);
            let next = at(index as isize + 1, self.last);
            let value = (here + (next - here) * part).clamp(-1.0, 1.0);
            out.extend_from_slice(&((value * 32767.0) as i16).to_le_bytes());
            self.place += step;
            made += 1;
        }
        self.place = (self.place - samples.len() as f64).max(-1.0);
        self.last = samples[samples.len() - 1];
    }
}

/// The sound of one request.
#[derive(Default)]
struct Feed {
    resampler: Resampler,
    kept: Vec<u8>,
    ended: bool,
    /// The recognition it goes to.
    job: Option<u64>,
}

static FEEDS: Mutex<Option<HashMap<Id, Feed>>> = Mutex::new(None);

fn feeds() -> MutexGuard<'static, Option<HashMap<Id, Feed>>> {
    FEEDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    methods(
        runtime::class_named("SFSpeechRecognitionRequest"),
        &[("contextualStrings", contextual_strings as usize)],
    );
    methods(
        runtime::class_named("SFSpeechAudioBufferRecognitionRequest"),
        &[
            ("appendAudioPCMBuffer:", append_buffer as usize),
            ("endAudio", end_audio as usize),
            ("nativeAudioFormat", native_format as usize),
        ],
    );
}

/// The words the game expects; none rather than nil until it names some.
extern "C" fn contextual_strings(this: Id, _: Sel) -> Id {
    match property_get(this, "contextualStrings").unwrap_or(0) as Id {
        0 => collections::array_autoreleased(&[]),
        words => words,
    }
}

pub(super) fn forget(request: Id) {
    let feed = feeds().as_mut().and_then(|feeds| feeds.remove(&request));
    drop(feed);
}

/// The recognition `job` of a request is over: nothing more is kept or sent for it.
pub(super) fn detach(request: Id, job: u64) {
    if let Some(feed) = feeds().as_mut().and_then(|feeds| feeds.get_mut(&request)) {
        if feed.job == Some(job) {
            feed.job = None;
            feed.ended = true;
            feed.kept = Vec::new();
        }
    }
}

fn send(job: u64, bytes: &[u8]) {
    phone_services::ask_with_bytes(SERVICE, "audio", &[&job.to_string()], bytes);
}

fn send_end(job: u64) {
    phone_services::ask(SERVICE, "end", &[&job.to_string()]);
}

/// Adds one channel of sound at `rate` to a request.
pub fn append(request: Id, rate: f64, samples: &[f32]) {
    if !super::has_phone() {
        return;
    }
    let ready = {
        let mut feeds = feeds();
        let feed = feeds.get_or_insert_with(HashMap::new).entry(request).or_default();
        if feed.ended {
            return;
        }
        let mut bytes = Vec::new();
        feed.resampler.convert(samples, rate, &mut bytes);
        match feed.job {
            Some(job) => Some((job, bytes)),
            None => {
                if feed.kept.len() + bytes.len() <= MOST_KEPT {
                    feed.kept.extend_from_slice(&bytes);
                }
                None
            }
        }
    };
    if let Some((job, bytes)) = ready {
        send(job, &bytes);
    }
}

extern "C" fn append_buffer(this: Id, _: Sel, buffer: Id) {
    let Some(samples) = buffers::samples_of(buffer) else {
        return;
    };
    // The first channel.
    let mut mono = vec![0.0; samples.length()];
    samples.read(0, 1, &mut mono);
    append(this, samples.format.rate, &mono);
}

extern "C" fn end_audio(this: Id, _: Sel) {
    let job = {
        let mut feeds = feeds();
        let feed = feeds.get_or_insert_with(HashMap::new).entry(this).or_default();
        let job = feed.job.filter(|_| !feed.ended);
        feed.ended = true;
        job
    };
    if let Some(job) = job {
        send_end(job);
    }
}

/// The format the recognizer likes best: one channel of 16 bits at 16 kHz.
extern "C" fn native_format(this: Id, _: Sel) -> Id {
    const BITS_16: usize = 3;
    if let Some(existing) = property_get(this, "nativeAudioFormat").filter(|&value| value != 0) {
        return existing as Id;
    }
    let format = formats::make_format(formats::common(BITS_16, RATE, 1, true));
    property_set_object(this, "nativeAudioFormat", format);
    format
}

/// Sends what a request holds to the recognition `job`, and from now on what still comes.
pub(super) fn attach(request: Id, job: u64) {
    let (kept, ended) = {
        let mut feeds = feeds();
        let feed = feeds.get_or_insert_with(HashMap::new).entry(request).or_default();
        feed.job = Some(job);
        (std::mem::take(&mut feed.kept), feed.ended)
    };
    for piece in kept.chunks(FILE_CHUNK) {
        send(job, piece);
    }
    if ended {
        send_end(job);
    }
}

/// Why a file's sound did not all reach the recognizer.
pub(super) enum FileTrouble {
    Unreadable,
    /// The recognizer stopped taking it.
    Stalled,
}

/// Pieces on their way to the phone for each file being read, and the news that one was taken.
static AHEAD: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);
static TAKEN: Condvar = Condvar::new();

fn ahead() -> MutexGuard<'static, Option<HashMap<u64, usize>>> {
    AHEAD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The phone has passed a piece of `job`'s sound on to the recognizer.
pub(super) fn taken(job: u64) {
    if let Some(count) = ahead().get_or_insert_with(HashMap::new).get_mut(&job) {
        *count = count.saturating_sub(1);
        TAKEN.notify_all();
    }
}

/// Sends a piece once the recognizer has room for it; false when the rest is of no use.
fn send_in_time(job: u64, bytes: &[u8]) -> Result<bool, FileTrouble> {
    let mut looks = 0;
    loop {
        if !tasks::is_under_way(job) {
            return Ok(false);
        }
        let mut counts = ahead();
        let count = counts.get_or_insert_with(HashMap::new).entry(job).or_default();
        if *count < MOST_AHEAD {
            *count += 1;
            drop(counts);
            send(job, bytes);
            return Ok(true);
        }
        let (counts, waited) = TAKEN
            .wait_timeout(counts, LOOK)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(counts);
        looks = if waited.timed_out() { looks + 1 } else { 0 };
        if looks > MOST_LOOKS {
            return Err(FileTrouble::Stalled);
        }
    }
}

/// Reads the whole file for the recognition `job`, as long as that goes on.
fn read_file(path: String, job: u64) -> Result<(), FileTrouble> {
    let (mut opened, rate) = music_decode::open(&Source::File(path)).map_err(|problem| {
        crate::log!("speech: a file could not be read: {problem}");
        FileTrouble::Unreadable
    })?;
    if !SOUND_RATES.contains(&rate) {
        return Err(FileTrouble::Unreadable);
    }
    let mut resampler = Resampler::default();
    let mut bytes = Vec::new();
    while let Some(stereo) = music_decode::decode_packet(&mut opened) {
        let mono: Vec<f32> = stereo.chunks_exact(2).map(|pair| (pair[0] + pair[1]) / 2.0).collect();
        resampler.convert(&mono, rate, &mut bytes);
        while bytes.len() >= FILE_CHUNK {
            if !send_in_time(job, &bytes[..FILE_CHUNK])? {
                return Ok(());
            }
            bytes.drain(..FILE_CHUNK);
        }
    }
    if send_in_time(job, &bytes)? {
        send_end(job);
    }
    Ok(())
}

/// Reads a sound file for the recognition `job` on a thread of its own; `failed` when it can't be done.
pub(super) fn send_file(path: String, job: u64, failed: impl FnOnce(FileTrouble) + Send + 'static) {
    let work = move || {
        let pool = counted::pool_mark();
        if let Err(trouble) = read_file(path, job) {
            failed(trouble);
        }
        if let Some(counts) = ahead().as_mut() {
            counts.remove(&job);
        }
        counted::pool_drain(pool);
    };
    if let Err(problem) = std::thread::Builder::new().name("ios-speech-file".into()).spawn(work) {
        crate::log!("speech: no thread to read a file: {problem}");
    }
}

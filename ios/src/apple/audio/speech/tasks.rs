//! `SFSpeechRecognitionTask`: one recognition, from its request to its last word, and what the game hears.
//!
//! Used by `super::recognizer`, which registers the methods that start one. Uses `super::sound_in` for the
//! sound, `services::phone_services` for the phone's news and the recognizer's queue for the game's calls.
//!
//! A task's calls to the game are made one after the other, and what they use is held until the last one.
//! As on an iPhone a game that was not allowed to listen hears nothing of a task until it cancels it.
//!
//! Main parts, in order: the recognitions under way, telling the game, starting, ending, finish and cancel,
//! what the phone tells, and the result objects.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};

use super::sound_in::{self, FileTrouble};
use super::{recognizer, SERVICE, SPEECH_ERROR_DOMAIN, SPEECH_UNAVAILABLE_CODE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, closure_block, BlockHeader};

/// `SFSpeechRecognitionTaskState`.
const STARTING: u64 = 0;
const RUNNING: u64 = 1;
const FINISHING: u64 = 2;
const CANCELING: u64 = 3;
const COMPLETED: u64 = 4;

/// Why a recognition ends without a result: domain, code and text of the error.
type Trouble = (&'static str, isize, &'static str);

/// The domain an iPhone's assistant names its troubles in.
const ASSISTANT: &str = "kAFAssistantErrorDomain";
const NO_SPEECH: Trouble = (ASSISTANT, 1110, "No speech detected");
const NOT_ALLOWED: Trouble = (ASSISTANT, 1700, "User denied access to speech recognition");
const STOPPED: Trouble = (ASSISTANT, 1101, "The recognizer stopped");
const CANCELLED: Trouble = ("kLSRErrorDomain", 301, "Recognition request was canceled");
const UNREADABLE: Trouble = (
    "AVFoundationErrorDomain",
    -11800,
    "The operation could not be completed",
);
const UNAVAILABLE: Trouble = (
    SPEECH_ERROR_DOMAIN,
    SPEECH_UNAVAILABLE_CODE,
    "Speech recognition is unavailable on this device",
);
/// Stands between the alternatives and between the parts; and between the fields of a part.
const BETWEEN_PARTS: char = '\u{1e}';
const BETWEEN_FIELDS: char = '\u{1d}';

/// One call to the game that waits for its turn.
type Call = Box<dyn FnOnce(&Recognition) + Send>;

/// The calls of one task that are still to be made.
#[derive(Default)]
struct Calls {
    waiting: VecDeque<Call>,
    /// Somebody is making them.
    running: bool,
}

/// A recognition and all it holds, let go of after its last call.
struct Recognition {
    job: u64,
    task: Id,
    recognizer: Id,
    request: Id,
    /// The game's block, copied, or 0.
    handler: usize,
    delegate: Id,
    partial: bool,
    /// The phone was asked to listen.
    listening: AtomicBool,
    /// Something was heard.
    heard: AtomicBool,
    calls: Mutex<Calls>,
}

impl Drop for Recognition {
    fn drop(&mut self) {
        if self.handler != 0 {
            block_release(self.handler as *mut BlockHeader);
        }
        for object in [self.task, self.recognizer, self.request, self.delegate] {
            counted::release(object);
        }
    }
}

static JOBS: Mutex<Vec<Arc<Recognition>>> = Mutex::new(Vec::new());

fn jobs() -> MutexGuard<'static, Vec<Arc<Recognition>>> {
    JOBS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn job_numbered(job: u64) -> Option<Arc<Recognition>> {
    jobs().iter().find(|one| one.job == job).cloned()
}

fn job_of(task: Id) -> Option<Arc<Recognition>> {
    jobs().iter().find(|one| one.task == task).cloned()
}

/// Whether a recognition is still under way; its sound is of no use once it is not.
pub(super) fn is_under_way(job: u64) -> bool {
    job_numbered(job).is_some()
}

/// Takes a recognition off the list.
fn take(job: u64) -> Option<Arc<Recognition>> {
    let taken = {
        let mut jobs = jobs();
        let place = jobs.iter().position(|one| one.job == job)?;
        jobs.remove(place)
    };
    sound_in::detach(taken.request, job);
    Some(taken)
}

pub(super) fn register() {
    methods(
        runtime::class_named("SFSpeechRecognitionTask"),
        &[("finish", finish as usize), ("cancel", cancel as usize)],
    );
}

/// Runs `work` on the recognizer's queue.
fn on_queue(recognizer: Id, work: impl FnOnce() + Send + 'static) {
    let queue = property_get(recognizer, "queue").unwrap_or(0) as Id;
    if queue != 0 && runtime::responds(queue, "addOperationWithBlock:") {
        let block = closure_block(Box::new(move || {
            let mark = counted::pool_mark();
            work();
            counted::pool_drain(mark);
        }));
        runtime::send(queue, "addOperationWithBlock:", &[block as usize]);
        block_release(block as *mut BlockHeader);
    } else {
        run_loop::post(run_loop::Work::Native(Box::new(work)));
    }
}

/// Makes a call to the game after those already waiting, also on a queue that runs many at once.
fn in_turn(one: &Arc<Recognition>, call: impl FnOnce(&Recognition) + Send + 'static) {
    {
        let mut calls = one.calls.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        calls.waiting.push_back(Box::new(call));
        if calls.running {
            return;
        }
        calls.running = true;
    }
    let one = Arc::clone(one);
    on_queue(one.recognizer, move || loop {
        let next = {
            let mut calls = one.calls.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let next = calls.waiting.pop_front();
            calls.running = next.is_some();
            next
        };
        let Some(call) = next else {
            break;
        };
        call(&one);
    });
}

fn call_handler(handler: usize, result: Id, error: Id) {
    if handler != 0 {
        let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
        let block: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
        block(handler, result, error);
    }
}

fn tell(delegate: Id, message: &str, arguments: &[usize]) {
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}

/// The last calls of a task that has no result.
fn fail(one: &Recognition, (domain, code, text): Trouble) {
    let failure = counted::autorelease(extras::error(domain, code, text));
    property_set(one.task, "state", COMPLETED);
    property_set_object(one.task, "error", failure);
    call_handler(one.handler, 0, failure);
    tell(
        one.delegate,
        "speechRecognitionTask:didFinishSuccessfully:",
        &[one.task, 0],
    );
}

/// Ends a recognition that has no result.
fn end_with_error(job: u64, trouble: Trouble) {
    if let Some(one) = take(job) {
        in_turn(&one, move |one| fail(one, trouble));
    }
}

/// The file a request reads: `None` for one fed with buffers.
fn file_of(request: Id) -> Option<String> {
    if request == 0 || !runtime::responds(request, "URL") {
        return None;
    }
    Some(match runtime::send(request, "URL", &[]) {
        0 => String::new(),
        url => match runtime::send(url, "path", &[]) {
            0 => String::new(),
            path => string::get(path),
        },
    })
}

/// Makes the task of a request and starts on it.
fn start(this: Id, request: Id, handler: usize, delegate: Id) -> Id {
    let task = counted::autorelease(runtime::alloc_instance(runtime::class_named("SFSpeechRecognitionTask")));
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let one = Arc::new(Recognition {
        job: NEXT.fetch_add(1, Ordering::Relaxed),
        task: counted::retain(task),
        recognizer: counted::retain(this),
        request: counted::retain(request),
        handler: match handler {
            0 => 0,
            handler => block_copy(handler as *mut BlockHeader) as usize,
        },
        delegate: counted::retain(delegate),
        partial: request != 0 && runtime::send(request, "shouldReportPartialResults", &[]) & 0xFF != 0,
        listening: AtomicBool::new(false),
        heard: AtomicBool::new(false),
        calls: Mutex::new(Calls::default()),
    });
    property_set(task, "state", STARTING);
    jobs().push(Arc::clone(&one));
    let file = file_of(request);
    let unreadable = file
        .as_ref()
        .is_some_and(|path| !std::fs::metadata(path).is_ok_and(|facts| facts.is_file()));
    if unreadable {
        end_with_error(one.job, UNREADABLE);
    } else if !recognizer::is_authorized() {
        // A task fed with buffers waits without a word, as on an iPhone; a file has an end to tell of.
        if file.is_some() {
            end_with_error(one.job, NOT_ALLOWED);
        }
    } else if recognizer::language_of(this).is_none() {
        end_with_error(one.job, UNAVAILABLE);
    } else {
        listen(&one, file);
    }
    task
}

/// Has the phone listen, and gives it the request's sound.
fn listen(one: &Arc<Recognition>, file: Option<String>) {
    static HEARING: Once = Once::new();
    HEARING.call_once(|| phone_services::listen(SERVICE, heard));
    one.listening.store(true, Ordering::Relaxed);
    let request = one.request;
    let flag = |name: &str| {
        if runtime::send(request, name, &[]) & 0xFF != 0 {
            "1"
        } else {
            "0"
        }
    };
    let language = recognizer::language_of(one.recognizer).unwrap_or_default();
    let hints = match runtime::send(request, "contextualStrings", &[]) {
        0 => String::new(),
        list => {
            let hints: Vec<String> = collections::array_items(list).into_iter().map(string::get).collect();
            hints.join(&BETWEEN_PARTS.to_string())
        }
    };
    let (number, partial) = (one.job.to_string(), if one.partial { "1" } else { "0" });
    let punctuation = flag("addsPunctuation");
    phone_services::ask(SERVICE, "listen", &[&number, &language, partial, punctuation, &hints]);
    in_turn(one, |one| {
        if property_get(one.task, "state") == Some(STARTING) {
            property_set(one.task, "state", RUNNING);
        }
    });
    match file {
        Some(path) => {
            let job = one.job;
            sound_in::send_file(path, job, move |trouble| {
                phone_services::ask(SERVICE, "cancel", &[&job.to_string()]);
                let trouble = match trouble {
                    FileTrouble::Unreadable => UNREADABLE,
                    FileTrouble::Stalled => STOPPED,
                };
                end_with_error(job, trouble);
            });
        }
        None => sound_in::attach(request, one.job),
    }
}

pub(super) extern "C" fn with_handler(this: Id, _: Sel, request: Id, handler: usize) -> Id {
    start(this, request, handler, 0)
}

pub(super) extern "C" fn with_delegate(this: Id, _: Sel, request: Id, delegate: Id) -> Id {
    start(this, request, 0, delegate)
}

extern "C" fn finish(this: Id, _: Sel) {
    property_set(this, "isFinishing", 1);
    let Some(one) = job_of(this) else {
        return;
    };
    if one.listening.load(Ordering::Relaxed) {
        property_set(this, "state", FINISHING);
        phone_services::ask(SERVICE, "end", &[&one.job.to_string()]);
    } else {
        end_with_error(one.job, NO_SPEECH);
    }
}

extern "C" fn cancel(this: Id, _: Sel) {
    property_set(this, "isCancelled", 1);
    let Some(one) = job_of(this).and_then(|found| take(found.job)) else {
        return;
    };
    let was_running = property_get(this, "state").is_some_and(|state| state != STARTING);
    property_set(this, "state", CANCELING);
    if one.listening.load(Ordering::Relaxed) {
        phone_services::ask(SERVICE, "cancel", &[&one.job.to_string()]);
    }
    in_turn(&one, move |one| {
        if was_running {
            tell(one.delegate, "speechRecognitionTaskWasCancelled:", &[one.task]);
        }
        // Without a word heard an iPhone calls it silence.
        let heard = one.heard.load(Ordering::Relaxed);
        fail(one, if heard { CANCELLED } else { NO_SPEECH });
    });
}

/// What the phone tells of a recognition, on any thread.
fn heard(news: &News) {
    let word = |place: usize| news.words.get(place).cloned().unwrap_or_default();
    let number: u64 = word(0).parse().unwrap_or(0);
    let Some(one) = job_numbered(number) else {
        return;
    };
    match news.event.as_str() {
        "taken" => sound_in::taken(number),
        "detected" => in_turn(&one, |one| {
            tell(one.delegate, "speechRecognitionDidDetectSpeech:", &[one.task]);
        }),
        "read" => in_turn(&one, |one| {
            tell(one.delegate, "speechRecognitionTaskFinishedReadingAudio:", &[one.task]);
        }),
        "partial" => {
            one.heard.store(true, Ordering::Relaxed);
            if one.partial {
                let text = word(1);
                in_turn(&one, move |one| {
                    let transcription = transcription(&text, "");
                    tell(
                        one.delegate,
                        "speechRecognitionTask:didHypothesizeTranscription:",
                        &[one.task, transcription],
                    );
                    call_handler(one.handler, result(&[transcription], false), 0);
                });
            }
        }
        "final" => {
            let (text, others, parts) = (word(1), word(2), word(3));
            let Some(one) = take(number) else {
                return;
            };
            in_turn(&one, move |one| {
                let mut all = vec![transcription(&text, &parts)];
                all.extend(
                    others
                        .split(BETWEEN_PARTS)
                        .filter(|other| !other.is_empty())
                        .map(|other| transcription(other, "")),
                );
                let result = result(&all, true);
                property_set(one.task, "state", COMPLETED);
                call_handler(one.handler, result, 0);
                tell(
                    one.delegate,
                    "speechRecognitionTask:didFinishRecognition:",
                    &[one.task, result],
                );
                tell(
                    one.delegate,
                    "speechRecognitionTask:didFinishSuccessfully:",
                    &[one.task, 1],
                );
            });
        }
        "error" => end_with_error(
            number,
            match word(1).as_str() {
                "silence" => NO_SPEECH,
                "denied" => NOT_ALLOWED,
                "unavailable" => UNAVAILABLE,
                _ => STOPPED,
            },
        ),
        _ => {}
    }
}

/// An object of one of the result classes.
fn made(class: &str) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(class)))
}

fn set_number(object: Id, key: &'static str, value: f64) {
    property_set(object, key, value.to_bits());
}

/// An `SFTranscription` of `text`. `parts` are its words as the phone timed them; without them times are 0.
fn transcription(text: &str, parts: &str) -> Id {
    let timed: Vec<(&str, f64, f64)> = parts
        .split(BETWEEN_PARTS)
        .filter_map(|part| {
            let mut fields = part.split(BETWEEN_FIELDS);
            let word = fields.next().filter(|word| !word.is_empty())?;
            let seconds = fields.next()?.parse::<f64>().ok()? / 1000.0;
            Some((word, seconds, fields.next()?.parse().ok()?))
        })
        .collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut from = 0;
    let segments: Vec<Id> = words
        .iter()
        .enumerate()
        .map(|(index, &word)| {
            let at = text[from..].find(word).map_or(from, |found| from + found);
            from = at + word.len();
            let segment = made("SFTranscriptionSegment");
            property_set_new(segment, "substring", string::make(word));
            property_set(segment, "rangeLoc", text[..at].encode_utf16().count() as u64);
            property_set(segment, "rangeLen", word.encode_utf16().count() as u64);
            if timed.len() == words.len() {
                let (_, start, sureness) = timed[index];
                let next = timed.get(index + 1).map_or(start, |next| next.1);
                set_number(segment, "timestamp", start);
                set_number(segment, "duration", (next - start).max(0.0));
                set_number(segment, "confidence", sureness);
            }
            property_set_object(segment, "alternativeSubstrings", collections::array_autoreleased(&[]));
            segment
        })
        .collect();
    let transcription = made("SFTranscription");
    property_set_new(transcription, "formattedString", string::make(text));
    property_set_object(transcription, "segments", collections::array_autoreleased(&segments));
    transcription
}

/// An `SFSpeechRecognitionResult`; the first transcription is the best.
fn result(transcriptions: &[Id], is_final: bool) -> Id {
    let result = made("SFSpeechRecognitionResult");
    property_set_object(
        result,
        "bestTranscription",
        transcriptions.first().copied().unwrap_or(0),
    );
    property_set_object(
        result,
        "transcriptions",
        collections::array_autoreleased(transcriptions),
    );
    property_set(result, "isFinal", u64::from(is_final));
    if is_final {
        property_set_object(result, "speechRecognitionMetadata", made("SFSpeechRecognitionMetadata"));
    }
    result
}

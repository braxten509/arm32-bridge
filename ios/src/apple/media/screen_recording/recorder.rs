//! `RPScreenRecorder`: recording to a preview or a file, live capture, and clips of the last seconds.
//!
//! Used by `super`. Uses `super::{frames, preview}` and `services::phone_services` for the question an
//! iPhone puts to the player, which the phone's screen shows.
//!
//! A yes is remembered for eight minutes, as on an iPhone. Every block is run on a background thread.
//!
//! Main parts, in order: errors, asking the player, where a film may go, recording, capture, clips, what the
//! recorder says of itself, and `register`.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::{frames, preview, SERVICE};
use crate::apple::audio::microphone;
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "com.apple.ReplayKit.RPRecordingErrorDomain";
/// Values of `RPRecordingErrorCode`.
const DECLINED: isize = -5801;
const NOT_STARTED: isize = -5803;
pub(super) const FAILED: isize = -5804;
const FAILED_TO_SAVE: isize = -5812;
const STOP_WITHOUT_START: isize = -5829;
const START_AGAIN: isize = -5830;
/// How long an iPhone does not ask again.
const REMEMBERED: Duration = Duration::from_secs(8 * 60);
/// Where a recording or a capture stands. The two don't run side by side, so they share it.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Idle,
    /// The player is being asked. The turn tells this start from one that a stop cancelled.
    Asking {
        capture: bool,
        turn: u64,
    },
    Recording,
    Capturing,
}

#[derive(Clone, Copy, PartialEq)]
enum Clips {
    Off,
    Asking(u64),
    On,
}

/// What runs. What it records changes in `frames` under this lock, so that the two agree.
struct State {
    stage: Stage,
    clips: Clips,
    turns: u64,
}

static STATE: Mutex<State> = Mutex::new(State {
    stage: Stage::Idle,
    clips: Clips::Off,
    turns: 0,
});
/// When the player last said yes, and whether to the microphone too.
static ALLOWED: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----- Errors -----

pub(super) fn error(code: isize) -> Id {
    let text = match code {
        DECLINED => "The user declined application recording",
        NOT_STARTED => "Recording failed to start",
        FAILED_TO_SAVE => "Recording failed to save",
        STOP_WITHOUT_START => "Failed due to attempting to stop a recording that wasn’t in recording state",
        START_AGAIN => "Failed due to attempting to start a recording that was already in recording state",
        _ => "The recording failed",
    };
    extras::error_autoreleased(ERROR_DOMAIN, code, text)
}

/// Tells a block that takes an error, later.
fn answer(done: Option<DoneBlock>, code: isize) {
    if let Some(done) = done {
        done_blocks::run(0, move || {
            let problem = if code == 0 { 0 } else { error(code) };
            done.give(&[problem]);
        });
    }
}

// ----- Asking the player -----

/// Asks as an iPhone does; `then` hears, on a background thread, whether to record, and if so whether with
/// the microphone.
fn permitted(microphone_wanted: bool, then: impl FnOnce(Option<bool>) + Send + 'static) {
    let remembered = *ALLOWED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((when, with)) = remembered {
        if when.elapsed() < REMEMBERED && with == microphone_wanted {
            return done_blocks::run(0, move || then(Some(with)));
        }
    }
    let wanted = if microphone_wanted { "1" } else { "0" };
    let game = permission::game_name();
    phone_services::ask_and_wait_for_news(SERVICE, "ask", &[wanted, &game], None, move |news| {
        let said = news.filter(|news| news.event == "allowed");
        let with = said.map(|news| news.words.first().is_some_and(|word| word == "1"));
        done_blocks::run(0, move || {
            let Some(with) = with else {
                return then(None);
            };
            *ALLOWED.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), with));
            if with {
                // Android's own question; without its yes the screen alone is recorded.
                microphone::ask(move |heard| done_blocks::run(0, move || then(Some(heard))));
            } else {
                then(Some(false));
            }
        });
    });
}

// ----- Where a film may go -----

fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        url => string::get(runtime::send(url, "path", &[])),
    }
}

/// Where a file the game names may be written: in its own folders, links followed.
fn place_of(wanted: &str) -> Option<String> {
    let path = Path::new(wanted);
    let folder = bundle::lies_in(path.parent()?.to_str()?, &[Some(bundle::home())])?;
    let place = folder.join(path.file_name()?);
    // A link already standing there would lead the writing elsewhere.
    let link = std::fs::symlink_metadata(&place).is_ok_and(|about| about.is_symlink());
    (!link).then(|| place.into_os_string().into_string().ok()).flatten()
}

/// Puts the finished film where the game wants it; an error code, or 0.
fn move_into(film: &str, wanted: &str) -> isize {
    let Some(place) = place_of(wanted) else {
        return FAILED_TO_SAVE;
    };
    // A copy where the two places are on different storage, only into a file that is not there yet.
    let copied = || {
        let mut from = std::fs::File::open(film)?;
        let mut into = std::fs::OpenOptions::new().write(true).create_new(true).open(&place)?;
        std::io::copy(&mut from, &mut into).map(drop)
    };
    match std::fs::rename(film, &place).or_else(|_| copied()) {
        Ok(()) => 0,
        Err(_) => FAILED_TO_SAVE,
    }
}

// ----- Recording -----

/// Takes the recorder for a start that now asks the player; its turn, or nothing where it is taken.
fn begin(capture: bool) -> Option<u64> {
    let mut state = state();
    if state.stage != Stage::Idle {
        return None;
    }
    state.turns += 1;
    let turn = state.turns;
    state.stage = Stage::Asking { capture, turn };
    Some(turn)
}

/// The player said no; the answer the start gets.
fn declined(pending: Stage) -> isize {
    let mut state = state();
    if state.stage != pending {
        return NOT_STARTED;
    }
    state.stage = Stage::Idle;
    DECLINED
}

fn begin_recording(recorder: Id, microphone_wanted: bool, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let Some(turn) = begin(false) else {
        return answer(done, START_AGAIN);
    };
    permitted(microphone_wanted, move |with| {
        let pending = Stage::Asking { capture: false, turn };
        let Some(with) = with else {
            return answer(done, declined(pending));
        };
        let film = frames::new_film(with);
        {
            let mut state = state();
            // A stop while the player was asked cancels this start.
            if state.stage != pending {
                drop(state);
                return answer(done, NOT_STARTED);
            }
            frames::put_film(film);
            state.stage = Stage::Recording;
        }
        property_set(recorder, "microphoneEnabled", u64::from(with));
        frames::bring_up_to_date();
        answer(done, 0);
    });
}

fn microphone_set(recorder: Id) -> bool {
    property_get(recorder, "microphoneEnabled").unwrap_or(0) != 0
}

extern "C" fn start(this: Id, _: Sel, handler: usize) {
    begin_recording(this, microphone_set(this), handler);
}

extern "C" fn start_with_microphone(this: Id, _: Sel, microphone_wanted: u8, handler: usize) {
    begin_recording(this, microphone_wanted != 0, handler);
}

/// Ends a recording, or cancels one still waiting for the player; the film of one that ran.
fn end_recording() -> Option<frames::Film> {
    let mut state = state();
    match state.stage {
        Stage::Recording => {
            state.stage = Stage::Idle;
            frames::take_film()
        }
        Stage::Asking { capture: false, .. } => {
            state.stage = Stage::Idle;
            None
        }
        _ => None,
    }
}

extern "C" fn stop(_: Id, _: Sel, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let film = end_recording();
    done_blocks::run(0, move || {
        let ran = film.is_some();
        let path = film.and_then(|film| {
            frames::bring_up_to_date();
            frames::finish_film(film)
        });
        let Some(done) = done else {
            return;
        };
        match path {
            Some(path) => done.give(&[preview::make(&path), 0]),
            None if ran => done.give(&[0, error(FAILED)]),
            None => done.give(&[0, error(STOP_WITHOUT_START)]),
        }
    });
}

extern "C" fn stop_into(_: Id, _: Sel, url: Id, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let wanted = path_of(url);
    let Some(film) = end_recording() else {
        return answer(done, STOP_WITHOUT_START);
    };
    done_blocks::run(0, move || {
        frames::bring_up_to_date();
        let code = match frames::finish_film(film) {
            None => FAILED,
            Some(film) => move_into(&film, &wanted),
        };
        answer(done, code);
    });
}

extern "C" fn discard(_: Id, _: Sel, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    done_blocks::run(0, move || {
        frames::discard();
        if let Some(done) = done {
            done.give(&[]);
        }
    });
}

// ----- Capture -----

extern "C" fn start_capture(this: Id, _: Sel, handler: usize, completion: usize) {
    let done = DoneBlock::new(completion, &[]);
    // Copied now: the game's block may be gone by the time the player answers.
    let handler = frames::Handler::new(handler);
    let Some(turn) = begin(true) else {
        return answer(done, START_AGAIN);
    };
    permitted(microphone_set(this), move |with| {
        let pending = Stage::Asking { capture: true, turn };
        let (Some(with), Some(handler)) = (with, handler) else {
            return answer(done, declined(pending));
        };
        {
            let mut state = state();
            if state.stage != pending {
                drop(state);
                return answer(done, NOT_STARTED);
            }
            frames::put_capture(handler, with);
            state.stage = Stage::Capturing;
        }
        property_set(this, "microphoneEnabled", u64::from(with));
        frames::bring_up_to_date();
        // Answered once the capture stands, so that a stop from inside the answer finds it.
        answer(done, 0);
    });
}

extern "C" fn stop_capture(_: Id, _: Sel, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let capture = {
        let mut state = state();
        match state.stage {
            Stage::Capturing => {
                state.stage = Stage::Idle;
                frames::take_capture()
            }
            Stage::Asking { capture: true, .. } => {
                state.stage = Stage::Idle;
                None
            }
            _ => None,
        }
    };
    let Some(capture) = capture else {
        return answer(done, STOP_WITHOUT_START);
    };
    done_blocks::run(0, move || {
        drop(capture);
        frames::bring_up_to_date();
        answer(done, 0);
    });
}

// ----- Clips -----

extern "C" fn start_clips(_: Id, _: Sel, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let turn = {
        let mut state = state();
        (state.clips == Clips::Off).then(|| {
            state.turns += 1;
            state.clips = Clips::Asking(state.turns);
            state.turns
        })
    };
    let Some(turn) = turn else {
        return answer(done, START_AGAIN);
    };
    permitted(false, move |with| {
        let code = {
            let mut state = state();
            if state.clips != Clips::Asking(turn) {
                NOT_STARTED
            } else if with.is_none() {
                state.clips = Clips::Off;
                DECLINED
            } else {
                frames::put_clips();
                state.clips = Clips::On;
                0
            }
        };
        if code == 0 {
            frames::bring_up_to_date();
        }
        answer(done, code);
    });
}

extern "C" fn stop_clips(_: Id, _: Sel, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let clips = {
        let mut state = state();
        let ran = state.clips == Clips::On;
        state.clips = Clips::Off;
        ran.then(frames::take_clips)
    };
    let Some(clips) = clips else {
        return answer(done, STOP_WITHOUT_START);
    };
    done_blocks::run(0, move || {
        drop(clips);
        frames::bring_up_to_date();
        answer(done, 0);
    });
}

extern "C" fn export_clip(_: Id, _: Sel, url: Id, seconds: f64, handler: usize) {
    let done = DoneBlock::new(handler, &[]);
    let wanted = path_of(url);
    if state().clips != Clips::On {
        return answer(done, FAILED);
    }
    done_blocks::run(0, move || {
        let code = match place_of(&wanted).map(|place| frames::write_clip(&place, seconds)) {
            Some(Ok(())) => 0,
            Some(Err(reason)) => {
                crate::log!("recording: no clip: {reason}");
                FAILED_TO_SAVE
            }
            None => FAILED_TO_SAVE,
        };
        answer(done, code);
    });
}

// ----- What the recorder says of itself -----

extern "C" fn is_available(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn is_recording(_: Id, _: Sel) -> bool {
    matches!(state().stage, Stage::Recording | Stage::Capturing)
}

/// A recording or the clips broke off by themselves.
pub(super) fn broke() {
    let mut state = state();
    if state.stage == Stage::Recording && !frames::has_film() {
        state.stage = Stage::Idle;
    }
    if state.clips == Clips::On && !frames::has_clips() {
        state.clips = Clips::Off;
    }
}

pub(super) fn register() {
    methods(
        runtime::class_named("RPScreenRecorder"),
        &[
            ("isAvailable", is_available as usize),
            ("isRecording", is_recording as usize),
            ("startRecordingWithHandler:", start as usize),
            (
                "startRecordingWithMicrophoneEnabled:handler:",
                start_with_microphone as usize,
            ),
            ("stopRecordingWithHandler:", stop as usize),
            ("stopRecordingWithOutputURL:completionHandler:", stop_into as usize),
            ("discardRecordingWithHandler:", discard as usize),
            ("startCaptureWithHandler:completionHandler:", start_capture as usize),
            ("stopCaptureWithHandler:", stop_capture as usize),
            ("startClipBufferingWithCompletionHandler:", start_clips as usize),
            ("stopClipBufferingWithCompletionHandler:", stop_clips as usize),
            ("exportClipToURL:duration:completionHandler:", export_clip as usize),
        ],
    );
}

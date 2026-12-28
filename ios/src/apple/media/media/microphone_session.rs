//! What the audio session says on a phone with a microphone: the permission to record and the inputs.
//!
//! Used by `super::register_microphone`, after the tables that answer for a phone without one. Uses
//! `audio::microphone`, `audio::sound`, `super::audio_route` and `shared::done_blocks`.
//!
//! Main parts, in order: `register`, the permission, and the inputs and timing.

use super::audio_route;
use crate::apple::audio::microphone::{self, State};
use crate::apple::audio::sound;
use crate::apple::core_data::collections;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The record permissions, which `AVAudioSession` and `AVAudioApplication` number alike.
const UNDETERMINED: usize = u32::from_be_bytes(*b"undt") as usize;
const DENIED: usize = u32::from_be_bytes(*b"deny") as usize;
const GRANTED: usize = u32::from_be_bytes(*b"grnt") as usize;
// The next two, and the two inputs at most, are the answers Apple's simulator recorded. A real phone
// says what it has, so only the pretend microphone of a PC gives them.

/// The delays of the built-in microphone and speaker.
const LATENCY: f64 = 0.0001_f32 as f64;
/// The time a slice of sound covers.
const SLICE_SECONDS: f64 = 0.01;

pub(super) fn register() {
    let session = runtime::class_named("AVAudioSession");
    methods(
        session,
        &[
            ("recordPermission", record_permission as usize),
            ("requestRecordPermission:", request_on_session as usize),
            ("isInputAvailable", yes as usize),
            ("inputIsAvailable", yes as usize),
            ("inputNumberOfChannels", one as usize),
            ("currentHardwareInputNumberOfChannels", one as usize),
            ("maximumInputNumberOfChannels", one as usize),
            ("availableInputs", available_inputs as usize),
            ("inputGain", input_gain as usize),
            ("sampleRate", sample_rate as usize),
            ("currentHardwareSampleRate", sample_rate as usize),
        ],
    );
    if microphone::pretending() {
        methods(
            session,
            &[
                ("maximumInputNumberOfChannels", two as usize),
                ("inputLatency", latency as usize),
                ("outputLatency", latency as usize),
                ("IOBufferDuration", slice_seconds as usize),
            ],
        );
    }
    let application = runtime::class_named("AVAudioApplication");
    methods(application, &[("recordPermission", record_permission as usize)]);
    class_methods(
        application,
        &[(
            "requestRecordPermissionWithCompletionHandler:",
            request_on_application as usize,
        )],
    );
}

extern "C" fn record_permission(_: Id, _: Sel) -> usize {
    match microphone::state() {
        State::NotAsked => UNDETERMINED,
        State::Allowed => GRANTED,
        State::Refused | State::RefusedForGood => DENIED,
    }
}

/// Asks, and tells the block on a thread that isn't the main one, as Apple does.
fn request(block: usize) {
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    microphone::ask(move |allowed| done_blocks::run(0, move || done.give(&[usize::from(allowed)])));
}

extern "C" fn request_on_session(_: Id, _: Sel, block: usize) {
    request(block);
}

extern "C" fn request_on_application(_: Class, _: Sel, block: usize) {
    request(block);
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn one(_: Id, _: Sel) -> isize {
    1
}

extern "C" fn two(_: Id, _: Sel) -> isize {
    2
}

extern "C" fn available_inputs(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[audio_route::microphone_port()])
}

extern "C" fn latency(_: Id, _: Sel) -> f64 {
    LATENCY
}

extern "C" fn sample_rate(_: Id, _: Sel) -> f64 {
    sound::output_timing().rate.unwrap_or(microphone::RATE)
}

extern "C" fn slice_seconds(_: Id, _: Sel) -> f64 {
    SLICE_SECONDS
}

extern "C" fn input_gain(_: Id, _: Sel) -> f32 {
    1.0
}

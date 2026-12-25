//! `AVSpeechSynthesizer`: reads texts aloud. No voice is installed here, so each text ends as soon as it starts.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::run_loop` and `crate::apple::shared`.
//!
//! Its delegate still hears of the start and the end, so a game that waits for the voice goes on.
//!
//! Main parts, in order: `register`, the properties, and speaking.

use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

pub(super) fn register() {
    let class = define_class("AVSpeechSynthesizer", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isSpeaking", stubs::return_false as usize),
            ("isPaused", stubs::return_false as usize),
            ("speakUtterance:", speak as usize),
            ("stopSpeakingAtBoundary:", refuse as usize),
            ("pauseSpeakingAtBoundary:", refuse as usize),
            ("continueSpeaking", stubs::return_false as usize),
            ("usesApplicationAudioSession", uses_session as usize),
            ("setUsesApplicationAudioSession:", set_uses_session as usize),
        ],
    );
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(uses_session, set_uses_session, "speechSession", bool, true);

/// Nothing is being said, so there is nothing to stop.
extern "C" fn refuse(_: Id, _: Sel, _boundary: isize) -> bool {
    false
}

extern "C" fn speak(this: Id, _: Sel, text: Id) {
    let (speaker, text) = (counted::retain(this), counted::retain(text));
    run_loop::post(Work::Native(Box::new(move || {
        let listener = delegate(speaker, 0);
        for message in [
            "speechSynthesizer:didStartSpeechUtterance:",
            "speechSynthesizer:didFinishSpeechUtterance:",
        ] {
            if listener != 0 && runtime::responds(listener, message) {
                runtime::send(listener, message, &[speaker, text]);
            }
        }
        counted::release(speaker);
        counted::release(text);
    })));
}

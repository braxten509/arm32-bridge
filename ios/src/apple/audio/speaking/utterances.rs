//! `AVSpeechUtterance`: a text with the voice, speed, pitch, loudness and pauses to speak it with.
//!
//! Used by `super` and by `super::synthesizer`, which reads an utterance when it speaks it. Uses
//! `shared::described` for the class and its plain properties.
//!
//! As on an iPhone, only what is below the least speed, pitch and loudness is raised when the game sets
//! it; the rest stays as set and is brought within what can be spoken only when used.
//!
//! Main parts, in order: `register`, the init methods, the setters, and `Spoken`, what an utterance asks for.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The speed an iPhone calls normal, on its scale of 0 to 1.
const USUAL_RATE: f64 = 0.5;
/// The pitch and loudness of an utterance made with a text.
const USUAL_PITCH: f64 = 1.0;
const USUAL_VOLUME: f64 = 1.0;
/// The lowest pitch an utterance keeps.
const LOWEST_PITCH: f32 = 0.5;
/// Android's speed, where 1 is normal, at Apple's 0, 0.5 and 1.
const SLOWEST: f64 = 0.25;
const FASTEST: f64 = 4.0;

/// What an utterance asks for, ready for the phone.
pub(super) struct Spoken {
    pub text: String,
    /// How parts of the text are pronounced: "start:length:IPA" for each.
    pub sounds: Vec<String>,
    pub rate: f64,
    pub pitch: f64,
    pub volume: f32,
    pub delay_before: f64,
    pub delay_after: f64,
}

pub(super) fn register() {
    describe(&[Described {
        name: "AVSpeechUtterance",
        // An utterance made with plain `init` has them all at 0.
        properties: &[
            ("speechString", Kind::Copied),
            ("attributedSpeechString", Kind::Copied),
            ("voice", Kind::Strong),
            ("rate", Kind::Single(0.0)),
            ("pitchMultiplier", Kind::Single(0.0)),
            ("volume", Kind::Single(0.0)),
            ("preUtteranceDelay", Kind::Real(0.0)),
            ("postUtteranceDelay", Kind::Real(0.0)),
            ("prefersAssistiveTechnologySettings", Kind::Flag(false)),
        ],
        ..BARE
    }]);
    let class = runtime::class_named("AVSpeechUtterance");
    class_methods(
        class,
        &[
            ("speechUtteranceWithString:", with_string as usize),
            ("speechUtteranceWithAttributedString:", with_attributed as usize),
            ("speechUtteranceWithSSMLRepresentation:", with_ssml as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithString:", init_string as usize),
            ("initWithAttributedString:", init_attributed as usize),
            ("initWithSSMLRepresentation:", init_ssml as usize),
            ("setRate:", set_rate as usize),
            ("setPitchMultiplier:", set_pitch as usize),
            ("setVolume:", set_volume as usize),
        ],
    );
}

fn keep(utterance: Id, key: &'static str, value: f64) {
    property_set(utterance, key, value.to_bits());
}

/// What every utterance made with a text starts from.
fn start_values(utterance: Id) {
    keep(utterance, "rate", USUAL_RATE);
    keep(utterance, "pitchMultiplier", USUAL_PITCH);
    keep(utterance, "volume", USUAL_VOLUME);
}

extern "C" fn init_string(this: Id, _: Sel, text: Id) -> Id {
    start_values(this);
    property_set_object(this, "speechString", text);
    this
}

extern "C" fn init_attributed(this: Id, _: Sel, text: Id) -> Id {
    start_values(this);
    property_set_object(this, "attributedSpeechString", text);
    if text != 0 {
        let plain = runtime::send(text, "string", &[]);
        property_set_object(this, "speechString", plain);
    }
    this
}

/// The text is what the marks surround; an iPhone makes nothing of what is not one `<speak>` element.
extern "C" fn init_ssml(this: Id, _: Sel, ssml: Id) -> Id {
    let written = match ssml {
        0 => String::new(),
        ssml => string::get(ssml),
    };
    let written = written.trim();
    let is_speak = written.starts_with("<speak") && (written.ends_with("</speak>") || written.ends_with("/>"));
    if !is_speak {
        counted::release(this);
        return 0;
    }
    let text = string::make(&without_marks(written));
    let made = runtime::send(this, "initWithString:", &[text]);
    counted::release(text);
    made
}

fn made(class: Class, init: &str, value: Id) -> Id {
    let object = runtime::send(runtime::send(class, "alloc", &[]), init, &[value]);
    if object == 0 {
        return 0;
    }
    counted::autorelease(object)
}

extern "C" fn with_string(class: Class, _: Sel, text: Id) -> Id {
    made(class, "initWithString:", text)
}

extern "C" fn with_attributed(class: Class, _: Sel, text: Id) -> Id {
    made(class, "initWithAttributedString:", text)
}

extern "C" fn with_ssml(class: Class, _: Sel, ssml: Id) -> Id {
    made(class, "initWithSSMLRepresentation:", ssml)
}

extern "C" fn set_rate(this: Id, _: Sel, rate: f32) {
    keep(this, "rate", f64::from(rate.max(0.0)));
}

extern "C" fn set_pitch(this: Id, _: Sel, pitch: f32) {
    keep(this, "pitchMultiplier", f64::from(pitch.max(LOWEST_PITCH)));
}

extern "C" fn set_volume(this: Id, _: Sel, volume: f32) {
    keep(this, "volume", f64::from(volume.max(0.0)));
}

/// Android's speed for Apple's.
fn speed(rate: f64) -> f64 {
    let rate = rate.clamp(0.0, 1.0);
    if rate <= USUAL_RATE {
        SLOWEST + (1.0 - SLOWEST) * rate / USUAL_RATE
    } else {
        1.0 + (FASTEST - 1.0) * (rate - USUAL_RATE) / (1.0 - USUAL_RATE)
    }
}

/// The text of SSML without its marks.
fn without_marks(marked: &str) -> String {
    const ENTITIES: [(&str, char); 5] = [
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&amp;", '&'),
    ];
    let mut text = String::new();
    let mut inside = false;
    for letter in marked.chars() {
        match letter {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => text.push(letter),
            _ => {}
        }
    }
    // The ampersand last, so that what it wrote is not read again.
    ENTITIES.iter().fold(text, |text, &(written, meant)| {
        text.replace(written, &meant.to_string())
    })
}

/// How an attributed string says its parts are pronounced.
fn sounds_of(attributed: Id) -> Vec<String> {
    let key = string::hand_out("AVSpeechSynthesisIPANotationAttribute");
    let length = runtime::send(attributed, "length", &[]);
    let mut sounds = Vec::new();
    let mut index = 0;
    while index < length {
        let mut range = [0usize; 2];
        let place = range.as_mut_ptr() as usize;
        let sound = runtime::send(attributed, "attribute:atIndex:effectiveRange:", &[key, index, place]);
        let [start, size] = range;
        if sound != 0 {
            sounds.push(format!("{start}:{size}:{}", string::get(sound)));
        }
        index = (start + size).max(index + 1);
    }
    sounds
}

/// The words an utterance holds; empty without any.
pub(super) fn text_of(utterance: Id) -> String {
    match property_get(utterance, "speechString").unwrap_or(0) as Id {
        0 => String::new(),
        text => string::get(text),
    }
}

/// Reads an utterance.
pub(super) fn spoken(utterance: Id) -> Spoken {
    let number = |key: &'static str, usual: f64| property_get(utterance, key).map_or(usual, f64::from_bits);
    let within = |value: f64, low: f64, high: f64, usual: f64| {
        if value.is_nan() {
            usual
        } else {
            value.clamp(low, high)
        }
    };
    let sounds = match property_get(utterance, "attributedSpeechString").unwrap_or(0) as Id {
        0 => Vec::new(),
        attributed => sounds_of(attributed),
    };
    Spoken {
        text: text_of(utterance),
        sounds,
        rate: speed(within(number("rate", USUAL_RATE), 0.0, 1.0, USUAL_RATE)),
        pitch: within(number("pitchMultiplier", USUAL_PITCH), 0.5, 2.0, USUAL_PITCH),
        volume: within(number("volume", USUAL_VOLUME), 0.0, 1.0, USUAL_VOLUME) as f32,
        delay_before: within(number("preUtteranceDelay", 0.0), 0.0, f64::MAX, 0.0),
        delay_after: within(number("postUtteranceDelay", 0.0), 0.0, f64::MAX, 0.0),
    }
}

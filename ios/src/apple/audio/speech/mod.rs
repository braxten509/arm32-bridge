//! Apple's Speech framework (`SFSpeechRecognizer` and its requests, tasks and transcriptions).
//!
//! Used by `crate::apple::register`, and by `media` for sound that comes in sample buffers. Uses the phone
//! service "hearing" (`IosHearing.kt`) through `services::phone_services`, and `shared::described` for the classes.
//!
//! Only Android's recognizer that works on the phone itself is used, so that nothing that is said leaves it.
//! Without one, or without a phone, recognition answers that it is unavailable.
//!
//! Main parts, in order: the parts, error constants, the languages, the class tables, and `register`.

mod recognizer;
mod sound_in;
mod tasks;

pub use sound_in::append as append_sound;

use crate::apple::core_data::string;
use crate::apple::services::phone_services;
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime;
use crate::loader::symbols::{leak, Registry};

const SPEECH_ERROR_DOMAIN: &str = "SFSpeechErrorDomain";
/// Documented speech recognition unavailable code.
const SPEECH_UNAVAILABLE_CODE: isize = 203;
/// The phone service that listens.
const SERVICE: &str = "hearing";

const SUPPORTED_SPEECH_LOCALES: &[&str] = &[
    "ar-SA",
    "ca-ES",
    "cs-CZ",
    "da-DK",
    "de-AT",
    "de-CH",
    "de-DE",
    "el-GR",
    "en-AE",
    "en-AU",
    "en-CA",
    "en-GB",
    "en-ID",
    "en-IE",
    "en-IN",
    "en-NZ",
    "en-PH",
    "en-SA",
    "en-SG",
    "en-US",
    "en-ZA",
    "es-419",
    "es-CL",
    "es-CO",
    "es-ES",
    "es-MX",
    "es-US",
    "fi-FI",
    "fr-BE",
    "fr-CA",
    "fr-CH",
    "fr-FR",
    "he-IL",
    "hi-IN",
    "hi-IN-translit",
    "hi-Latn",
    "hr-HR",
    "hu-HU",
    "id-ID",
    "it-CH",
    "it-IT",
    "ja-JP",
    "ko-KR",
    "ms-MY",
    "nb-NO",
    "nl-BE",
    "nl-NL",
    "pl-PL",
    "pt-BR",
    "pt-PT",
    "ro-RO",
    "ru-RU",
    "sk-SK",
    "sv-SE",
    "th-TH",
    "tr-TR",
    "uk-UA",
    "vi-VN",
    "wuu-CN",
    "yue-CN",
    "zh-CN",
    "zh-HK",
    "zh-TW",
];

const SPEECH_CLASSES: &[Described] = &[
    Described {
        name: "SFSpeechRecognizer",
        properties: &[("delegate", Kind::Weak)],
        ..BARE
    },
    Described {
        name: "SFAcousticFeature",
        properties: &[
            ("acousticFeatureValuePerFrame", Kind::Strong),
            ("frameDuration", Kind::Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "SFVoiceAnalytics",
        properties: &[
            ("jitter", Kind::Strong),
            ("pitch", Kind::Strong),
            ("shimmer", Kind::Strong),
            ("voicing", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SFTranscriptionSegment",
        properties: &[
            ("substring", Kind::Text("")),
            ("timestamp", Kind::Real(0.0)),
            ("duration", Kind::Real(0.0)),
            ("confidence", Kind::Single(0.0)),
            ("alternativeSubstrings", Kind::Strong),
            ("voiceAnalytics", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SFTranscription",
        properties: &[
            ("formattedString", Kind::Text("")),
            ("segments", Kind::Strong),
            ("speakingRate", Kind::Real(0.0)),
            ("averagePauseDuration", Kind::Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechRecognitionMetadata",
        properties: &[
            ("speakingRate", Kind::Real(0.0)),
            ("averagePauseDuration", Kind::Real(0.0)),
            ("speechStartTimestamp", Kind::Real(0.0)),
            ("speechDuration", Kind::Real(0.0)),
            ("voiceAnalytics", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechRecognitionResult",
        properties: &[
            ("bestTranscription", Kind::Strong),
            ("transcriptions", Kind::Strong),
            ("isFinal", Kind::Flag(true)),
            ("speechRecognitionMetadata", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechRecognitionTask",
        properties: &[
            ("state", Kind::Whole(0)),
            ("isFinishing", Kind::Flag(false)),
            ("isCancelled", Kind::Flag(false)),
            ("error", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechLanguageModelConfiguration",
        properties: &[
            ("languageModel", Kind::Copied),
            ("vocabulary", Kind::Copied),
            ("weight", Kind::Strong),
        ],
        of_object: &[
            ("initWithLanguageModel:", Answer::Fill(&["languageModel"])),
            (
                "initWithLanguageModel:vocabulary:",
                Answer::Fill(&["languageModel", "vocabulary"]),
            ),
            (
                "initWithLanguageModel:vocabulary:weight:",
                Answer::Fill(&["languageModel", "vocabulary", "weight"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechLanguageModel",
        of_class: &[
            (
                "prepareCustomLanguageModelForUrl:configuration:completion:",
                Answer::Tell(
                    2,
                    &[Failure(
                        SPEECH_ERROR_DOMAIN,
                        SPEECH_UNAVAILABLE_CODE,
                        "Speech language model preparation is unavailable",
                    )],
                ),
            ),
            (
                "prepareCustomLanguageModelForUrl:configuration:ignoresCache:completion:",
                Answer::Tell(
                    3,
                    &[Failure(
                        SPEECH_ERROR_DOMAIN,
                        SPEECH_UNAVAILABLE_CODE,
                        "Speech language model preparation is unavailable",
                    )],
                ),
            ),
            (
                "prepareCustomLanguageModelForUrl:clientIdentifier:configuration:completion:",
                Answer::Tell(
                    3,
                    &[Failure(
                        SPEECH_ERROR_DOMAIN,
                        SPEECH_UNAVAILABLE_CODE,
                        "Speech language model preparation is unavailable",
                    )],
                ),
            ),
            (
                "prepareCustomLanguageModelForUrl:clientIdentifier:configuration:ignoresCache:completion:",
                Answer::Tell(
                    4,
                    &[Failure(
                        SPEECH_ERROR_DOMAIN,
                        SPEECH_UNAVAILABLE_CODE,
                        "Speech language model preparation is unavailable",
                    )],
                ),
            ),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechRecognitionRequest",
        properties: &[
            ("taskHint", Kind::Whole(0)),
            ("shouldReportPartialResults", Kind::Flag(true)),
            ("contextualStrings", Kind::Copied),
            ("interactionIdentifier", Kind::Copied),
            ("requiresOnDeviceRecognition", Kind::Flag(false)),
            ("addsPunctuation", Kind::Flag(false)),
            ("customizedLanguageModel", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "SFSpeechURLRecognitionRequest",
        parent: "SFSpeechRecognitionRequest",
        properties: &[("URL", Kind::Copied)],
        of_object: &[("initWithURL:", Answer::Fill(&["URL"]))],
        ..BARE
    },
    Described {
        name: "SFSpeechAudioBufferRecognitionRequest",
        parent: "SFSpeechRecognitionRequest",
        properties: &[("nativeAudioFormat", Kind::Strong)],
        ..BARE
    },
];

/// Registers Speech classes, their methods, and `SFSpeechErrorDomain`.
pub fn register(registry: &mut Registry) {
    registry.data("SFSpeechErrorDomain", leak(string::make(SPEECH_ERROR_DOMAIN)));
    describe(SPEECH_CLASSES);
    recognizer::register();
    sound_in::register();
    tasks::register();
    // A game makes these again and again.
    for class in SPEECH_CLASSES.iter().map(|described| described.name) {
        if class == "SFSpeechAudioBufferRecognitionRequest" {
            sweeper::sweep_releasing_class(runtime::class_named(class), sound_in::forget);
        } else {
            sweeper::sweep_releasing_class(runtime::class_named(class), |_| {});
        }
    }
}

/// Whether there is a phone that can recognize speech on its own.
fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

//! Apple Speech recognition framework (`SFSpeechRecognizer`, requests, tasks, transcriptions).
//!
//! Used by `crate::apple::register` after `services::unavailable::register` (which defines
//! `SFSpeechRecognizer`). Uses `core_data::string`, `services::extras`,
//! `shared::{counted, described, object, properties}`, `apple_objects::runtime`,
//! `apple_system::mach`, and `loader::symbols`.
//!
//! Main parts, in order: error constants, `SPEECH_CLASSES` table, `register`, and speech
//! recognizer and task handlers.

use crate::apple::core_data::{run_loop, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, closure_block, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const SPEECH_ERROR_DOMAIN: &str = "SFSpeechErrorDomain";
/// Documented speech recognition unavailable code.
const SPEECH_UNAVAILABLE_CODE: isize = 203;
const NATIVE_SPEECH_COMMON_FORMAT: usize = 3;
const NATIVE_SPEECH_SAMPLE_RATE: f64 = 16_000.0;
const NATIVE_SPEECH_CHANNELS: u32 = 1;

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

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TextRange {
    location: usize,
    length: usize,
}

const SPEECH_CLASSES: &[Described] = &[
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
            ("confidence", Kind::Real(0.0)),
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
            ("state", Kind::Whole(4)),
            ("isFinishing", Kind::Flag(false)),
            ("isCancelled", Kind::Flag(false)),
            ("error", Kind::Strong),
        ],
        of_object: &[
            ("finish", Answer::Set("isFinishing", 1)),
            ("cancel", Answer::Set("isCancelled", 1)),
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
        of_object: &[
            ("appendAudioPCMBuffer:", Answer::Nothing),
            ("appendAudioSampleBuffer:", Answer::Nothing),
            ("endAudio", Answer::Nothing),
        ],
        ..BARE
    },
];

/// Registers Speech classes, recognizer extensions, and `SFSpeechErrorDomain`.
pub fn register(registry: &mut Registry) {
    registry.data("SFSpeechErrorDomain", leak(string::make(SPEECH_ERROR_DOMAIN)));
    describe(SPEECH_CLASSES);
    wire_speech_extensions();
}

fn wire_speech_extensions() {
    let segment = runtime::class_named("SFTranscriptionSegment");
    methods(segment, &[("substringRange", segment_substring_range as usize)]);

    let buffer_request = runtime::class_named("SFSpeechAudioBufferRecognitionRequest");
    if buffer_request != 0 {
        methods(
            buffer_request,
            &[("nativeAudioFormat", buffer_request_native_format as usize)],
        );
    }

    let recognizer = runtime::class_named("SFSpeechRecognizer");
    if recognizer != 0 {
        class_methods(
            recognizer,
            &[("supportedLocales", recognizer_supported_locales as usize)],
        );
        methods(
            recognizer,
            &[
                ("init", recognizer_init as usize),
                ("initWithLocale:", recognizer_init_locale as usize),
                ("locale", recognizer_locale as usize),
                ("supportsOnDeviceRecognition", recognizer_supports_on_device as usize),
                (
                    "setSupportsOnDeviceRecognition:",
                    recognizer_set_supports_on_device as usize,
                ),
                ("defaultTaskHint", recognizer_task_hint as usize),
                ("setDefaultTaskHint:", recognizer_set_task_hint as usize),
                ("queue", recognizer_queue as usize),
                ("setQueue:", recognizer_set_queue as usize),
                (
                    "recognitionTaskWithRequest:resultHandler:",
                    recognizer_task_handler as usize,
                ),
                (
                    "recognitionTaskWithRequest:delegate:",
                    recognizer_task_delegate as usize,
                ),
            ],
        );
    }
}

// ----- Speech handlers -----

extern "C" fn segment_substring_range(this: Id, _: Sel) -> TextRange {
    TextRange {
        location: property_get(this, "rangeLoc").unwrap_or(0) as usize,
        length: property_get(this, "rangeLen").unwrap_or(0) as usize,
    }
}

fn is_supported_locale_identifier(identifier: &str) -> bool {
    let trimmed = identifier.split('@').next().unwrap_or(identifier);
    let normalized = trimmed.replace('_', "-").to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if SUPPORTED_SPEECH_LOCALES
        .iter()
        .any(|candidate| candidate.to_ascii_lowercase() == normalized)
    {
        return true;
    }
    if !normalized.contains('-') {
        let prefix = format!("{normalized}-");
        return SUPPORTED_SPEECH_LOCALES
            .iter()
            .any(|candidate| candidate.to_ascii_lowercase().starts_with(&prefix));
    }
    false
}

extern "C" fn recognizer_supported_locales(_: Class, _: Sel) -> Id {
    let locale_class = runtime::class_named("NSLocale") as Id;
    let mut locales = Vec::with_capacity(SUPPORTED_SPEECH_LOCALES.len());
    for &identifier in SUPPORTED_SPEECH_LOCALES {
        let name = counted::autorelease(string::make(identifier));
        let locale = runtime::send(locale_class, "localeWithLocaleIdentifier:", &[name]);
        if locale != 0 {
            locales.push(locale);
        }
    }
    counted::autorelease(extras::set_from(&locales))
}

extern "C" fn recognizer_init(this: Id, _: Sel) -> Id {
    let locale_class = runtime::class_named("NSLocale") as Id;
    let current = runtime::send(locale_class, "currentLocale", &[]);
    let current_id = if current != 0 {
        string::get(runtime::send(current, "localeIdentifier", &[]))
    } else {
        String::new()
    };
    let chosen = if is_supported_locale_identifier(&current_id) {
        current
    } else {
        let fallback = counted::autorelease(string::make("en_US"));
        runtime::send(locale_class, "localeWithLocaleIdentifier:", &[fallback])
    };
    recognizer_init_locale(this, 0, chosen)
}

extern "C" fn recognizer_init_locale(this: Id, _: Sel, locale: Id) -> Id {
    if locale == 0 {
        counted::release(this);
        return 0;
    }
    let identifier_object = runtime::send(locale, "localeIdentifier", &[]);
    let identifier = if identifier_object != 0 {
        string::get(identifier_object)
    } else {
        String::new()
    };
    if !is_supported_locale_identifier(&identifier) {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "locale", locale);
    let queue = runtime::send(runtime::class_named("NSOperationQueue") as Id, "mainQueue", &[]);
    property_set_object(this, "queue", queue);
    this
}

extern "C" fn recognizer_supports_on_device(this: Id, _: Sel) -> bool {
    property_get(this, "supportsOnDeviceRecognition").unwrap_or(0) != 0
}

extern "C" fn recognizer_set_supports_on_device(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsOnDeviceRecognition", value as u64);
}

extern "C" fn buffer_request_native_format(this: Id, _: Sel) -> Id {
    if let Some(existing) = property_get(this, "nativeAudioFormat").filter(|&value| value != 0) {
        return existing as Id;
    }
    let format_class = runtime::class_named("AVAudioFormat");
    let selector = runtime::sel("initWithCommonFormat:sampleRate:channels:interleaved:");
    let allocated = runtime::alloc_instance(format_class);
    let Some(implementation) = runtime::imp_for(allocated, selector) else {
        counted::release(allocated);
        return 0;
    };
    let call: extern "C" fn(Id, Sel, usize, f64, u32, u8) -> Id = unsafe { std::mem::transmute(implementation) };
    let created = call(
        allocated,
        selector,
        NATIVE_SPEECH_COMMON_FORMAT,
        NATIVE_SPEECH_SAMPLE_RATE,
        NATIVE_SPEECH_CHANNELS,
        0,
    );
    if created == 0 {
        return 0;
    }
    let autoreleased = counted::autorelease(created);
    property_set_object(this, "nativeAudioFormat", autoreleased);
    autoreleased
}

extern "C" fn recognizer_locale(this: Id, _: Sel) -> Id {
    property_get(this, "locale").unwrap_or(0) as Id
}

extern "C" fn recognizer_task_hint(this: Id, _: Sel) -> isize {
    property_get(this, "defaultTaskHint").unwrap_or(0) as isize
}

extern "C" fn recognizer_set_task_hint(this: Id, _: Sel, hint: isize) {
    property_set(this, "defaultTaskHint", hint as u64);
}

extern "C" fn recognizer_queue(this: Id, _: Sel) -> Id {
    property_get(this, "queue").unwrap_or(0) as Id
}

extern "C" fn recognizer_set_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, "queue", queue);
}

fn make_failed_speech_task() -> (Id, Id) {
    let error = counted::autorelease(extras::error(
        SPEECH_ERROR_DOMAIN,
        SPEECH_UNAVAILABLE_CODE,
        "Speech recognition is unavailable on this device",
    ));
    let task = counted::autorelease(runtime::alloc_instance(runtime::class_named("SFSpeechRecognitionTask")));
    property_set(task, "state", 4);
    property_set_object(task, "error", error);
    (task, error)
}

fn enqueue_on_recognizer_queue(recognizer: Id, work: impl FnOnce() + Send + 'static) {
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

extern "C" fn recognizer_task_handler(this: Id, _: Sel, _request: Id, handler: usize) -> Id {
    let (task, error) = make_failed_speech_task();
    if handler != 0 {
        let copied = block_copy(handler as *mut BlockHeader) as usize;
        if copied != 0 {
            let kept_error = counted::retain(error);
            enqueue_on_recognizer_queue(this, move || {
                let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
                if invoke != 0 {
                    let block: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
                    block(copied, 0, counted::autorelease(kept_error));
                } else {
                    counted::release(kept_error);
                }
                block_release(copied as *mut BlockHeader);
            });
        }
    }
    task
}

extern "C" fn recognizer_task_delegate(this: Id, _: Sel, _request: Id, delegate: Id) -> Id {
    let (task, _) = make_failed_speech_task();
    if delegate != 0 {
        let kept_delegate = counted::retain(delegate);
        let kept_task = counted::retain(task);
        enqueue_on_recognizer_queue(this, move || {
            if runtime::responds(kept_delegate, "speechRecognitionTask:didFinishSuccessfully:") {
                runtime::send(
                    kept_delegate,
                    "speechRecognitionTask:didFinishSuccessfully:",
                    &[kept_task, 0],
                );
            }
            counted::release(kept_task);
            counted::release(kept_delegate);
        });
    }
    task
}

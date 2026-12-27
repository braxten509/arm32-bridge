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

extern "C" fn recognizer_supported_locales(_: Class, _: Sel) -> Id {
    counted::autorelease(extras::set_from(&[]))
}

extern "C" fn recognizer_init(this: Id, _: Sel) -> Id {
    let locale = runtime::send(runtime::class_named("NSLocale") as Id, "currentLocale", &[]);
    recognizer_init_locale(this, 0, locale)
}

extern "C" fn recognizer_init_locale(this: Id, _: Sel, locale: Id) -> Id {
    property_set_object(this, "locale", locale);
    let queue = runtime::send(runtime::class_named("NSOperationQueue") as Id, "mainQueue", &[]);
    property_set_object(this, "queue", queue);
    this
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

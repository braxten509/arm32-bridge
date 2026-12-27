//! Recording, filming, cutting and writing films, as tables: what this phone's bridge doesn't do.
//!
//! Used by `super::register`. Uses `crate::apple::core_data`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, described, object}` and `crate::apple_objects::runtime`.
//!
//! Each answers as an iPhone does where the player refused the microphone or a file can't be used: it says no
//! at once, so that a game goes on without it.
//!
//! Main parts, in order: `register`, the tables (recording, filming, cutting, music by notes), and the answers
//! that aren't whole numbers or are told later.

use crate::apple::core_data::{collections, run_loop};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{self, EmptyList, Fill, Itself, Make, Nothing, Real, Tell, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const NO: isize = 0;
/// How quiet a microphone is that hears nothing, in decibels.
const SILENCE: f32 = -160.0;
/// Why a film can't be cut or written; `AVErrorUnknown` is its number.
const DOMAIN: &str = "AVFoundationErrorDomain";
const CANNOT: isize = -11800;
const CANNOT_TEXT: &str = "The operation could not be completed";

/// Fails with that error, which goes to the argument of this place.
const fn cannot(place: usize) -> Answer {
    Answer::Fails(place, DOMAIN, CANNOT, CANNOT_TEXT)
}

const NO_CAMERA: Told = Failure(
    "AVFoundationErrorDomain",
    -11852,
    "This app is not authorized to use the camera.",
);

pub(super) fn register() {
    for table in [RECORDING, FILMING, CUTTING, NOTES] {
        describe(table);
    }
    methods(
        runtime::class_named("AVAudioRecorder"),
        &[
            ("averagePowerForChannel:", silence as usize),
            ("peakPowerForChannel:", silence as usize),
        ],
    );
    methods(
        runtime::class_named("AVCapturePhotoOutput"),
        &[("capturePhotoWithSettings:delegate:", no_photo as usize)],
    );
    methods(
        runtime::class_named("AVCaptureMovieFileOutput"),
        &[("startRecordingToOutputFileURL:recordingDelegate:", no_film as usize)],
    );
}

const RECORDING: &[Described] = &[Described {
    name: "AVAudioRecorder",
    properties: &[
        ("url", Strong),
        ("settings", Copied),
        ("format", Strong),
        ("delegate", Weak),
        ("meteringEnabled", Flag(false)),
        ("channelAssignments", Copied),
    ],
    of_object: &[
        ("initWithURL:settings:error:", Fill(&["url", "settings"])),
        ("initWithURL:format:error:", Fill(&["url", "format"])),
        ("prepareToRecord", Whole(NO)),
        ("record", Whole(NO)),
        ("recordAtTime:", Whole(NO)),
        ("recordForDuration:", Whole(NO)),
        ("recordAtTime:forDuration:", Whole(NO)),
        ("isRecording", Whole(NO)),
        ("pause", Nothing),
        ("stop", Nothing),
        ("deleteRecording", Whole(NO)),
        ("updateMeters", Nothing),
        ("currentTime", Real(0.0)),
        ("deviceCurrentTime", Real(0.0)),
    ],
    ..BARE
}];

const FILMING: &[Described] = &[
    Described {
        name: "AVCaptureMetadataOutput",
        parent: "AVCaptureOutput",
        properties: &[("metadataObjectTypes", Copied), ("metadataObjectsDelegate", Weak)],
        of_object: &[
            ("setMetadataObjectsDelegate:queue:", Fill(&["metadataObjectsDelegate"])),
            ("availableMetadataObjectTypes", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "AVCaptureStillImageOutput",
        parent: "AVCaptureOutput",
        properties: &[
            ("outputSettings", Copied),
            ("highResolutionStillImageOutputEnabled", Flag(false)),
        ],
        of_class: &[("jpegStillImageNSDataRepresentation:", Nothing)],
        of_object: &[
            ("isCapturingStillImage", Whole(NO)),
            ("availableImageDataCodecTypes", EmptyList),
            (
                "captureStillImageAsynchronouslyFromConnection:completionHandler:",
                Tell(1, &[Told::Whole(0), NO_CAMERA]),
            ),
        ],
    },
    Described {
        name: "AVCaptureMovieFileOutput",
        parent: "AVCaptureOutput",
        of_object: &[("isRecording", Whole(NO)), ("stopRecording", Nothing)],
        ..BARE
    },
    Described {
        name: "AVCapturePhotoSettings",
        properties: &[
            ("format", Copied),
            ("flashMode", Number(0)),
            ("highResolutionPhotoEnabled", Flag(false)),
            ("previewPhotoFormat", Copied),
        ],
        of_class: &[
            ("photoSettings", Make(&[])),
            ("photoSettingsWithFormat:", Make(&["format"])),
        ],
        ..BARE
    },
    Described {
        name: "AVCapturePhotoOutput",
        parent: "AVCaptureOutput",
        properties: &[
            ("highResolutionCaptureEnabled", Flag(false)),
            ("livePhotoCaptureEnabled", Flag(false)),
        ],
        of_object: &[
            ("availablePhotoCodecTypes", EmptyList),
            ("supportedFlashModes", EmptyList),
        ],
        ..BARE
    },
];

const CUTTING: &[Described] = &[Described {
    name: "AVSynchronizedLayer",
    parent: "CALayer",
    properties: &[("playerItem", Strong)],
    of_class: &[("synchronizedLayerWithPlayerItem:", Make(&["playerItem"]))],
    ..BARE
}];

/// Music written as notes, which needs a bank of instruments this phone doesn't have.
const NOTES: &[Described] = &[
    Described {
        name: "AVMIDIPlayer",
        properties: &[("rate", Single(1.0)), ("currentPosition", Kind::Real(0.0))],
        of_object: &[
            ("initWithContentsOfURL:soundBankURL:error:", Itself),
            ("initWithData:soundBankURL:error:", Itself),
            ("prepareToPlay", Nothing),
            ("play:", Tell(0, &[])),
            ("stop", Nothing),
            ("isPlaying", Whole(NO)),
            ("duration", Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "AVAudioSequencer",
        properties: &[
            ("rate", Single(1.0)),
            ("currentPositionInBeats", Kind::Real(0.0)),
            ("currentPositionInSeconds", Kind::Real(0.0)),
        ],
        of_object: &[
            ("initWithAudioEngine:", Itself),
            ("loadFromURL:options:error:", cannot(2)),
            ("loadFromData:options:error:", cannot(2)),
            ("prepareToPlay", Nothing),
            ("startAndReturnError:", cannot(0)),
            ("stop", Nothing),
            ("isPlaying", Whole(NO)),
            ("tracks", EmptyList),
        ],
        ..BARE
    },
];

extern "C" fn silence(_this: Id, _: Sel, _channel: usize) -> f32 {
    SILENCE
}

/// Tells `listener` later that something about `output` failed, with each message it knows.
fn tell_failure(output: Id, listener: Id, messages: &'static [&'static str], middle: Vec<Id>, denied: bool) {
    if listener == 0 {
        return;
    }
    let held: Vec<Id> = [output, listener].into_iter().chain(middle.iter().copied()).collect();
    held.iter().for_each(|&object| counted::keep(object));
    let work = move || {
        let error = if denied {
            extras::error(DOMAIN, -11852, "This app is not authorized to use the camera.")
        } else {
            extras::error(DOMAIN, CANNOT, CANNOT_TEXT)
        };
        for message in messages {
            if runtime::responds(listener, message) {
                let arguments: Vec<usize> = [output].into_iter().chain(middle).chain([error]).collect();
                runtime::send(listener, message, &arguments);
                break;
            }
        }
        counted::release(error);
        held.into_iter().for_each(counted::release);
    };
    run_loop::post(run_loop::Work::Native(Box::new(work)));
}

extern "C" fn no_photo(this: Id, _: Sel, _settings: Id, delegate: Id) {
    let messages = &["captureOutput:didFinishProcessingPhoto:error:"];
    tell_failure(this, delegate, messages, vec![0], true);
    let messages = &["captureOutput:didFinishCaptureForResolvedSettings:error:"];
    tell_failure(this, delegate, messages, vec![0], true);
}

extern "C" fn no_film(this: Id, _: Sel, place: Id, delegate: Id) {
    let messages = &["captureOutput:didFinishRecordingToOutputFileAtURL:fromConnections:error:"];
    let none = counted::autorelease(collections::array_from(&[]));
    tell_failure(this, delegate, messages, vec![place, none], true);
}

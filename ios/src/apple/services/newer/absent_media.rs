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
use crate::apple::shared::described::Answer::{
    self, EmptyList, Fill, Itself, Make, Nothing, Real, Tell, Trouble, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const NO: isize = 0;
/// `AVAssetExportSessionStatusFailed` and `AVAssetWriterStatusFailed`.
const EXPORT_FAILED: isize = 4;
const WRITER_FAILED: isize = 3;
/// How quiet a microphone is that hears nothing, in decibels.
const SILENCE: f32 = -160.0;
/// Why a film can't be cut or written; `AVErrorUnknown` is its number.
const DOMAIN: &str = "AVFoundationErrorDomain";
const CANNOT: isize = -11800;
const CANNOT_TEXT: &str = "The operation could not be completed";
const WHY: Answer = Trouble(DOMAIN, CANNOT, CANNOT_TEXT);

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
    class_methods(
        runtime::class_named("AVAssetWriter"),
        &[("assetWriterWithURL:fileType:error:", no_writer as usize)],
    );
    methods(
        runtime::class_named("AVCapturePhotoOutput"),
        &[("capturePhotoWithSettings:delegate:", no_photo as usize)],
    );
    methods(
        runtime::class_named("AVCaptureMovieFileOutput"),
        &[("startRecordingToOutputFileURL:recordingDelegate:", no_film as usize)],
    );
    methods(
        runtime::class_named("AVAssetImageGenerator"),
        &[(
            "generateCGImagesAsynchronouslyForTimes:completionHandler:",
            no_images as usize,
        )],
    );
    methods(
        runtime::class_named("AVMutableComposition"),
        &[("addMutableTrackWithMediaType:preferredTrackID:", new_track as usize)],
    );
    methods(
        runtime::class_named("AVAssetWriter"),
        &[("initWithURL:fileType:error:", no_writer as usize)],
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

const CUTTING: &[Described] = &[
    Described {
        name: "AVAssetImageGenerator",
        properties: &[
            ("asset", Strong),
            ("appliesPreferredTrackTransform", Flag(false)),
            ("maximumSize", Kind::Pair("maximumHeight")),
            ("apertureMode", Copied),
            ("videoComposition", Copied),
        ],
        of_class: &[("assetImageGeneratorWithAsset:", Make(&["asset"]))],
        of_object: &[
            ("initWithAsset:", Fill(&["asset"])),
            ("copyCGImageAtTime:actualTime:error:", cannot(2)),
            ("cancelAllCGImageGeneration", Nothing),
            ("setRequestedTimeToleranceBefore:", Nothing),
            ("setRequestedTimeToleranceAfter:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVAssetWriterInput",
        properties: &[
            ("mediaType", Copied),
            ("outputSettings", Copied),
            ("expectsMediaDataInRealTime", Flag(false)),
            ("metadata", Copied),
        ],
        of_class: &[(
            "assetWriterInputWithMediaType:outputSettings:",
            Make(&["mediaType", "outputSettings"]),
        )],
        of_object: &[
            (
                "initWithMediaType:outputSettings:",
                Fill(&["mediaType", "outputSettings"]),
            ),
            ("isReadyForMoreMediaData", Whole(NO)),
            ("appendSampleBuffer:", Whole(NO)),
            ("markAsFinished", Nothing),
            ("requestMediaDataWhenReadyOnQueue:usingBlock:", Nothing),
            ("setTransform:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVAssetWriterInputPixelBufferAdaptor",
        properties: &[("assetWriterInput", Strong), ("sourcePixelBufferAttributes", Copied)],
        of_class: &[(
            "assetWriterInputPixelBufferAdaptorWithAssetWriterInput:sourcePixelBufferAttributes:",
            Make(&["assetWriterInput", "sourcePixelBufferAttributes"]),
        )],
        of_object: &[
            (
                "initWithAssetWriterInput:sourcePixelBufferAttributes:",
                Fill(&["assetWriterInput", "sourcePixelBufferAttributes"]),
            ),
            ("pixelBufferPool", Nothing),
            ("appendPixelBuffer:withPresentationTime:", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "AVAssetWriter",
        properties: &[("shouldOptimizeForNetworkUse", Flag(false)), ("metadata", Copied)],
        of_object: &[
            ("status", Whole(WRITER_FAILED)),
            ("error", WHY),
            ("inputs", EmptyList),
            ("canAddInput:", Whole(NO)),
            ("addInput:", Nothing),
            ("startWriting", Whole(NO)),
            ("startSessionAtSourceTime:", Nothing),
            ("endSessionAtSourceTime:", Nothing),
            ("cancelWriting", Nothing),
            ("finishWriting", Whole(NO)),
            ("finishWritingWithCompletionHandler:", Tell(0, &[])),
        ],
        ..BARE
    },
    Described {
        name: "AVAssetExportSession",
        properties: &[
            ("asset", Strong),
            ("presetName", Copied),
            ("outputURL", Copied),
            ("outputFileType", Copied),
            ("shouldOptimizeForNetworkUse", Flag(false)),
            ("videoComposition", Copied),
            ("audioMix", Copied),
            ("metadata", Copied),
        ],
        of_class: &[
            ("exportSessionWithAsset:presetName:", Make(&["asset", "presetName"])),
            ("allExportPresets", EmptyList),
            ("exportPresetsCompatibleWithAsset:", EmptyList),
            (
                "determineCompatibilityOfExportPreset:withAsset:outputFileType:completionHandler:",
                Tell(3, &[Told::Whole(NO)]),
            ),
        ],
        of_object: &[
            ("initWithAsset:presetName:", Fill(&["asset", "presetName"])),
            ("status", Whole(EXPORT_FAILED)),
            ("error", WHY),
            ("progress", Answer::Single(0.0)),
            ("supportedFileTypes", EmptyList),
            ("exportAsynchronouslyWithCompletionHandler:", Tell(0, &[])),
            ("cancelExport", Nothing),
            ("setTimeRange:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVMutableCompositionTrack",
        parent: "AVAssetTrack",
        properties: &[("mediaType", Copied)],
        of_object: &[
            ("insertTimeRange:ofTrack:atTime:error:", cannot(3)),
            ("insertEmptyTimeRange:", Nothing),
            ("removeTimeRange:", Nothing),
            ("scaleTimeRange:toDuration:", Nothing),
            ("setPreferredTransform:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVComposition",
        parent: "AVAsset",
        of_class: &[("composition", Make(&[]))],
        ..BARE
    },
    Described {
        name: "AVMutableComposition",
        parent: "AVComposition",
        of_object: &[
            ("mutableTrackCompatibleWithTrack:", Nothing),
            ("removeTrack:", Nothing),
            ("insertTimeRange:ofAsset:atTime:error:", cannot(3)),
            ("insertEmptyTimeRange:", Nothing),
            ("removeTimeRange:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVVideoComposition",
        properties: &[
            ("instructions", Copied),
            ("renderSize", Kind::Pair("renderHeight")),
            ("animationTool", Strong),
            ("renderScale", Single(1.0)),
        ],
        of_class: &[
            ("videoComposition", Make(&[])),
            ("videoCompositionWithPropertiesOfAsset:", Make(&[])),
        ],
        ..BARE
    },
    Described {
        name: "AVMutableVideoComposition",
        parent: "AVVideoComposition",
        of_object: &[("setFrameDuration:", Nothing)],
        ..BARE
    },
    Described {
        name: "AVVideoCompositionInstruction",
        properties: &[
            ("layerInstructions", Copied),
            ("enablePostProcessing", Flag(true)),
            ("backgroundColor", Number(0)),
        ],
        of_class: &[("videoCompositionInstruction", Make(&[]))],
        of_object: &[("setTimeRange:", Nothing)],
        ..BARE
    },
    Described {
        name: "AVMutableVideoCompositionInstruction",
        parent: "AVVideoCompositionInstruction",
        ..BARE
    },
    Described {
        name: "AVVideoCompositionLayerInstruction",
        properties: &[("trackID", Number(0))],
        of_class: &[
            ("videoCompositionLayerInstruction", Make(&[])),
            ("videoCompositionLayerInstructionWithAssetTrack:", Make(&[])),
        ],
        of_object: &[
            ("setTransform:atTime:", Nothing),
            ("setOpacity:atTime:", Nothing),
            ("setTransformRampFromStartTransform:toEndTransform:timeRange:", Nothing),
            ("setOpacityRampFromStartOpacity:toEndOpacity:timeRange:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVMutableVideoCompositionLayerInstruction",
        parent: "AVVideoCompositionLayerInstruction",
        ..BARE
    },
    Described {
        name: "AVVideoCompositionCoreAnimationTool",
        of_class: &[
            (
                "videoCompositionCoreAnimationToolWithPostProcessingAsVideoLayer:inLayer:",
                Make(&[]),
            ),
            (
                "videoCompositionCoreAnimationToolWithAdditionalLayer:asTrackID:",
                Make(&[]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AVSynchronizedLayer",
        parent: "CALayer",
        properties: &[("playerItem", Strong)],
        of_class: &[("synchronizedLayerWithPlayerItem:", Make(&["playerItem"]))],
        ..BARE
    },
    Described {
        name: "AVMediaSelectionGroup",
        of_object: &[("options", EmptyList), ("allowsEmptySelection", Whole(1))],
        ..BARE
    },
    Described {
        name: "AVPlayerItemAccessLog",
        of_object: &[("events", EmptyList)],
        ..BARE
    },
    Described {
        name: "AVPlayerItemErrorLog",
        of_object: &[("events", EmptyList)],
        ..BARE
    },
];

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

/// Without a writer the error tells why.
extern "C" fn no_writer(_this: Id, _: Sel, _place: Id, _kind: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = counted::autorelease(extras::error(DOMAIN, CANNOT, "Cannot Create File")) };
    }
    0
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

/// `CMTime`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

/// `AVAssetImageGeneratorFailed`.
const IMAGE_FAILED: isize = 1;

/// Tells for each time that there is no picture of it.
extern "C" fn no_images(_this: Id, _: Sel, times: Id, block: usize) {
    if block == 0 {
        return;
    }
    let selector = runtime::sel("CMTimeValue");
    let moments = collections::array_items(times).into_iter().filter_map(|value| {
        let found = runtime::imp_for(value, selector)?;
        // SAFETY: the method takes nothing and answers a `CMTime`.
        let ask: extern "C" fn(Id, Sel) -> Time = unsafe { std::mem::transmute(found) };
        Some(ask(value, selector))
    });
    let moments: Vec<Time> = moments.collect();
    let block = mach::block_copy(block as *mut mach::BlockHeader) as usize;
    let work = move || {
        for time in moments {
            let error = extras::error(DOMAIN, CANNOT, CANNOT_TEXT);
            // SAFETY: a block starts with this header, and this one takes a time, a picture, the time the
            // picture is really of, how it went and an error. Such large values are passed by address.
            let header = block as *const mach::BlockHeader;
            let tell: extern "C" fn(usize, Time, Id, Time, isize, Id) =
                unsafe { std::mem::transmute((*header).invoke) };
            tell(block, time, 0, time, IMAGE_FAILED, error);
            counted::release(error);
        }
        mach::block_release(block as *mut mach::BlockHeader);
    };
    run_loop::post(run_loop::Work::Native(Box::new(work)));
}

/// An empty track of a film that is put together.
extern "C" fn new_track(_this: Id, _: Sel, kind: Id, _wanted_number: i32) -> Id {
    let class = runtime::class_named("AVMutableCompositionTrack");
    let track = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(track, "setMediaType:", &[kind]);
    counted::autorelease(track)
}

//! Recording, filming, cutting and writing films, as tables: what this phone's bridge doesn't do.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object}` and
//! `crate::apple_objects::runtime`.
//!
//! Each answers as an iPhone does where the player refused the microphone or a file can't be used: it says no
//! at once, so that a game goes on without it.
//!
//! Main parts, in order: `register`, the tables (recording, filming, cutting, music by notes), and the answers
//! that aren't whole numbers.

use crate::apple::shared::described::Answer::{EmptyList, Fill, Itself, Make, Nothing, Real, Sent, Tell, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const NO: isize = 0;
/// `AVAssetExportSessionStatusFailed` and `AVAssetWriterStatusFailed`.
const EXPORT_FAILED: isize = 4;
const WRITER_FAILED: isize = 3;
/// How quiet a microphone is that hears nothing, in decibels.
const SILENCE: f32 = -160.0;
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
        of_object: &[
            ("isRecording", Whole(NO)),
            ("startRecordingToOutputFileURL:recordingDelegate:", Nothing),
            ("stopRecording", Nothing),
        ],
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
            ("capturePhotoWithSettings:delegate:", Nothing),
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
            ("copyCGImageAtTime:actualTime:error:", Nothing),
            ("generateCGImagesAsynchronouslyForTimes:completionHandler:", Nothing),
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
            ("insertTimeRange:ofTrack:atTime:error:", Whole(NO)),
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
            (
                "addMutableTrackWithMediaType:preferredTrackID:",
                Sent("AVMutableCompositionTrack", "new"),
            ),
            ("mutableTrackCompatibleWithTrack:", Nothing),
            ("removeTrack:", Nothing),
            ("insertTimeRange:ofAsset:atTime:error:", Whole(NO)),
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
            ("loadFromURL:options:error:", Whole(NO)),
            ("loadFromData:options:error:", Whole(NO)),
            ("prepareToPlay", Nothing),
            ("startAndReturnError:", Whole(NO)),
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
        let text = "Cannot Create File";
        let problem = crate::apple::services::extras::error("AVFoundationErrorDomain", CANNOT_CREATE, text);
        unsafe { *error = crate::apple::shared::counted::autorelease(problem) };
    }
    0
}

/// `AVErrorUnknown`.
const CANNOT_CREATE: isize = -11800;

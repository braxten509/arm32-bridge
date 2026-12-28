//! Vision request class descriptor tables (`VNRequest` and subclasses).
//!
//! Used by `super::requests`. Uses `shared::described::{Answer, Described, Kind, BARE}`.
//!
//! Main parts, in order: `REQUEST_CLASSES` class table.

use super::{ERROR_UNSUPPORTED_REVISION, VISION_ERROR_DOMAIN};
use crate::apple::shared::described::{Answer, Described, Kind, BARE};

pub(super) const SUPPORTED_SYMBOLOGIES: &[&str] = &[
    "VNBarcodeSymbologyAztec",
    "VNBarcodeSymbologyCodabar",
    "VNBarcodeSymbologyCode128",
    "VNBarcodeSymbologyCode39",
    "VNBarcodeSymbologyCode39Checksum",
    "VNBarcodeSymbologyCode39FullASCII",
    "VNBarcodeSymbologyCode39FullASCIIChecksum",
    "VNBarcodeSymbologyCode93",
    "VNBarcodeSymbologyDataMatrix",
    "VNBarcodeSymbologyEAN13",
    "VNBarcodeSymbologyEAN8",
    "VNBarcodeSymbologyI2of5",
    "VNBarcodeSymbologyI2of5Checksum",
    "VNBarcodeSymbologyITF14",
    "VNBarcodeSymbologyMSIPlessey",
    "VNBarcodeSymbologyPDF417",
    "VNBarcodeSymbologyQR",
    "VNBarcodeSymbologyUPCE",
];

/// Returns Apple's current/default revision number for a `VNRequest` subclass name.
pub(super) fn current_revision_for_class(class_name: &str) -> usize {
    match class_name {
        "VNDetectBarcodesRequest" => 4,
        "VNDetectFaceCaptureQualityRequest"
        | "VNDetectFaceLandmarksRequest"
        | "VNDetectFaceRectanglesRequest"
        | "VNRecognizeTextRequest" => 3,
        "VNClassifyImageRequest"
        | "VNDetectHumanRectanglesRequest"
        | "VNGenerateAttentionBasedSaliencyImageRequest"
        | "VNGenerateImageFeaturePrintRequest"
        | "VNGenerateObjectnessBasedSaliencyImageRequest"
        | "VNRecognizeAnimalsRequest"
        | "VNGenerateOpticalFlowRequest"
        | "VNTrackObjectRequest" => 2,
        _ => 1,
    }
}

pub(super) const REQUEST_CLASSES: &[Described] = &[
    Described {
        name: "VNRequest",
        properties: &[
            ("preferBackgroundProcessing", Kind::Flag(false)),
            ("usesCPUOnly", Kind::Flag(false)),
            ("results", Kind::Copied),
            ("revision", Kind::Whole(1)),
            ("indeterminate", Kind::Flag(true)),
            ("progressHandler", Kind::Whole(0)),
        ],
        of_object: &[
            ("cancel", Answer::Nothing),
            ("computeDeviceForComputeStage:", Answer::Nothing),
            ("setComputeDevice:forComputeStage:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "VNImageBasedRequest",
        parent: "VNRequest",
        ..BARE
    },
    Described {
        name: "VNTargetedImageRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNStatefulRequest",
        parent: "VNImageBasedRequest",
        properties: &[("minimumLatencyFrameCount", Kind::Whole(1))],
        ..BARE
    },
    Described {
        name: "VNTrackingRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("inputObservation", Kind::Strong),
            ("trackingLevel", Kind::Whole(0)),
            ("isLastFrame", Kind::Flag(false)),
        ],
        of_object: &[("supportedNumberOfTrackersAndReturnError:", Answer::Whole(1))],
        ..BARE
    },
    Described {
        name: "VNDetectBarcodesRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("symbologies", Kind::Copied),
            ("coalesceCompositeSymbologies", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectRectanglesRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("minimumAspectRatio", Kind::Single(0.5)),
            ("maximumAspectRatio", Kind::Single(1.0)),
            ("quadratureTolerance", Kind::Single(30.0)),
            ("minimumSize", Kind::Single(0.2)),
            ("minimumConfidence", Kind::Single(0.0)),
            ("maximumObservations", Kind::Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectContoursRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("contrastAdjustment", Kind::Single(2.0)),
            ("contrastPivot", Kind::Strong),
            ("detectsDarkOnLight", Kind::Flag(true)),
            ("detectDarkOnLight", Kind::Flag(true)),
            ("maximumImageDimension", Kind::Whole(512)),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectHorizonRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNImageRegistrationRequest",
        parent: "VNTargetedImageRequest",
        ..BARE
    },
    Described {
        name: "VNTranslationalImageRegistrationRequest",
        parent: "VNImageRegistrationRequest",
        ..BARE
    },
    Described {
        name: "VNHomographicImageRegistrationRequest",
        parent: "VNImageRegistrationRequest",
        ..BARE
    },
    Described {
        name: "VNGenerateImageFeaturePrintRequest",
        parent: "VNImageBasedRequest",
        properties: &[("imageCropAndScaleOption", Kind::Whole(2))],
        ..BARE
    },
    Described {
        name: "VNGenerateAttentionBasedSaliencyImageRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNGenerateObjectnessBasedSaliencyImageRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNTrackObjectRequest",
        parent: "VNTrackingRequest",
        ..BARE
    },
    Described {
        name: "VNTrackRectangleRequest",
        parent: "VNTrackingRequest",
        ..BARE
    },
    Described {
        name: "VNTrackTranslationalImageRegistrationRequest",
        parent: "VNStatefulRequest",
        ..BARE
    },
    Described {
        name: "VNTrackHomographicImageRegistrationRequest",
        parent: "VNStatefulRequest",
        ..BARE
    },
    Described {
        name: "VNDetectFaceRectanglesRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNDetectFaceLandmarksRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("constellation", Kind::Whole(2)),
            ("inputFaceObservations", Kind::Copied),
        ],
        of_class: &[("revision:supportsConstellation:", Answer::Whole(0))],
        ..BARE
    },
    Described {
        name: "VNDetectFaceCaptureQualityRequest",
        parent: "VNImageBasedRequest",
        properties: &[("inputFaceObservations", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNDetectTextRectanglesRequest",
        parent: "VNImageBasedRequest",
        properties: &[("reportCharacterBoxes", Kind::Flag(false))],
        ..BARE
    },
    Described {
        name: "VNRecognizeTextRequest",
        parent: "VNImageBasedRequest",
        properties: &[
            ("recognitionLanguages", Kind::Copied),
            ("customWords", Kind::Copied),
            ("recognitionLevel", Kind::Whole(0)),
            ("usesLanguageCorrection", Kind::Flag(true)),
            ("automaticallyDetectsLanguage", Kind::Flag(false)),
            ("minimumTextHeight", Kind::Single(0.0)),
        ],
        of_class: &[(
            "supportedRecognitionLanguagesForTextRecognitionLevel:revision:error:",
            Answer::Fails(
                2,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        of_object: &[(
            "supportedRecognitionLanguagesAndReturnError:",
            Answer::Fails(
                0,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
    },
    Described {
        name: "VNClassifyImageRequest",
        parent: "VNImageBasedRequest",
        of_class: &[(
            "knownClassificationsForRevision:error:",
            Answer::Fails(
                1,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        of_object: &[(
            "supportedIdentifiersAndReturnError:",
            Answer::Fails(
                0,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        ..BARE
    },
    Described {
        name: "VNRecognizeAnimalsRequest",
        parent: "VNImageBasedRequest",
        of_class: &[(
            "knownAnimalIdentifiersForRevision:error:",
            Answer::Fails(
                1,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        of_object: &[(
            "supportedIdentifiersAndReturnError:",
            Answer::Fails(
                0,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        ..BARE
    },
    Described {
        name: "VNDetectHumanRectanglesRequest",
        parent: "VNImageBasedRequest",
        properties: &[("upperBodyOnly", Kind::Flag(true))],
        ..BARE
    },
    Described {
        name: "VNDetectHumanBodyPoseRequest",
        parent: "VNImageBasedRequest",
        of_class: &[
            (
                "supportedJointNamesForRevision:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesForRevision:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
        of_object: &[
            (
                "supportedJointNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectHumanBodyPose3DRequest",
        parent: "VNStatefulRequest",
        of_object: &[
            (
                "supportedJointNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectHumanHandPoseRequest",
        parent: "VNImageBasedRequest",
        properties: &[("maximumHandCount", Kind::Whole(2))],
        of_class: &[
            (
                "supportedJointNamesForRevision:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesForRevision:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
        of_object: &[
            (
                "supportedJointNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
    },
    Described {
        name: "VNDetectAnimalBodyPoseRequest",
        parent: "VNImageBasedRequest",
        of_object: &[
            (
                "supportedJointNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
            (
                "supportedJointsGroupNamesAndReturnError:",
                Answer::Fails(
                    0,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Model revision unsupported",
                ),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNGeneratePersonSegmentationRequest",
        parent: "VNStatefulRequest",
        properties: &[
            ("qualityLevel", Kind::Whole(1)),
            ("outputPixelFormat", Kind::Whole(0x4C303038)),
        ],
        of_object: &[(
            "supportedOutputPixelFormatsAndReturnError:",
            Answer::Fails(
                0,
                VISION_ERROR_DOMAIN,
                ERROR_UNSUPPORTED_REVISION,
                "Model revision unsupported",
            ),
        )],
        ..BARE
    },
    Described {
        name: "VNGeneratePersonInstanceMaskRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNGenerateForegroundInstanceMaskRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNGenerateOpticalFlowRequest",
        parent: "VNTargetedImageRequest",
        properties: &[
            ("computationAccuracy", Kind::Whole(1)),
            ("outputPixelFormat", Kind::Whole(0x32433066)),
            ("keepNetworkOutput", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "VNTrackOpticalFlowRequest",
        parent: "VNStatefulRequest",
        properties: &[
            ("computationAccuracy", Kind::Whole(1)),
            ("outputPixelFormat", Kind::Whole(0x32433066)),
            ("keepNetworkOutput", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectDocumentSegmentationRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNCalculateImageAestheticsScoresRequest",
        parent: "VNImageBasedRequest",
        ..BARE
    },
    Described {
        name: "VNDetectTrajectoriesRequest",
        parent: "VNStatefulRequest",
        properties: &[
            ("trajectoryLength", Kind::Whole(5)),
            ("objectMinimumNormalizedRadius", Kind::Single(0.0)),
            ("objectMaximumNormalizedRadius", Kind::Single(1.0)),
            ("minimumObjectSize", Kind::Single(0.0)),
            ("maximumObjectSize", Kind::Single(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "VNCoreMLModel",
        properties: &[
            ("inputImageFeatureName", Kind::Copied),
            ("featureProvider", Kind::Strong),
            ("mlModel", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "VNCoreMLRequest",
        parent: "VNImageBasedRequest",
        properties: &[("model", Kind::Strong), ("imageCropAndScaleOption", Kind::Whole(0))],
        ..BARE
    },
];

//! Vision observation class descriptor tables (`VNObservation` and subclasses).
//!
//! Used by `super::observations`. Uses `shared::described::{Answer, Described, Kind, BARE}`.
//!
//! Main parts, in order: `OBSERVATIONS` class table.

use super::ERROR_DATA_UNAVAILABLE;
use crate::apple::shared::described::{Answer, Described, Kind, BARE};

pub(super) const OBSERVATIONS: &[Described] = &[
    Described {
        name: "VNObservation",
        properties: &[
            ("uuid", Kind::Strong),
            ("confidence", Kind::Single(1.0)),
            ("requestRevision", Kind::Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "VNDetectedObjectObservation",
        parent: "VNObservation",
        properties: &[("globalSegmentationMask", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "VNRectangleObservation",
        parent: "VNDetectedObjectObservation",
        ..BARE
    },
    Described {
        name: "VNBarcodeObservation",
        parent: "VNRectangleObservation",
        properties: &[
            ("symbology", Kind::Copied),
            ("barcodeDescriptor", Kind::Strong),
            ("payloadStringValue", Kind::Copied),
            ("payloadData", Kind::Copied),
            ("isGS1DataCarrier", Kind::Flag(false)),
            ("isColorInverted", Kind::Flag(false)),
            ("supplementalCompositeType", Kind::Whole(0)),
            ("supplementalPayloadString", Kind::Copied),
            ("supplementalPayloadData", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "VNTextObservation",
        parent: "VNRectangleObservation",
        properties: &[("characterBoxes", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNRecognizedText",
        properties: &[("string", Kind::Copied), ("confidence", Kind::Single(0.0))],
        of_object: &[("boundingBoxForRange:error:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "VNRecognizedTextObservation",
        parent: "VNRectangleObservation",
        of_object: &[("topCandidates:", Answer::EmptyList)],
        ..BARE
    },
    Described {
        name: "VNFaceLandmarkRegion",
        properties: &[("pointCount", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "VNFaceLandmarkRegion2D",
        parent: "VNFaceLandmarkRegion",
        properties: &[
            ("pointsClassification", Kind::Whole(0)),
            ("precisionEstimatesPerPoint", Kind::Copied),
        ],
        of_object: &[
            ("normalizedPoints", Answer::Nothing),
            ("pointsInImageOfSize:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "VNFaceLandmarks",
        properties: &[("confidence", Kind::Single(0.0))],
        ..BARE
    },
    Described {
        name: "VNFaceLandmarks2D",
        parent: "VNFaceLandmarks",
        properties: &[
            ("allPoints", Kind::Strong),
            ("faceContour", Kind::Strong),
            ("leftEye", Kind::Strong),
            ("rightEye", Kind::Strong),
            ("leftEyebrow", Kind::Strong),
            ("rightEyebrow", Kind::Strong),
            ("nose", Kind::Strong),
            ("noseCrest", Kind::Strong),
            ("medianLine", Kind::Strong),
            ("outerLips", Kind::Strong),
            ("innerLips", Kind::Strong),
            ("leftPupil", Kind::Strong),
            ("rightPupil", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "VNFaceObservation",
        parent: "VNDetectedObjectObservation",
        properties: &[
            ("landmarks", Kind::Strong),
            ("faceCaptureQuality", Kind::Strong),
            ("roll", Kind::Strong),
            ("yaw", Kind::Strong),
            ("pitch", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "VNClassificationObservation",
        parent: "VNObservation",
        properties: &[
            ("identifier", Kind::Copied),
            ("hasPrecisionRecallCurve", Kind::Flag(false)),
        ],
        of_object: &[
            ("hasMinimumRecall:forPrecision:", Answer::Whole(0)),
            ("hasMinimumPrecision:forRecall:", Answer::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "VNRecognizedObjectObservation",
        parent: "VNDetectedObjectObservation",
        properties: &[("labels", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNCoreMLFeatureValueObservation",
        parent: "VNObservation",
        properties: &[("featureName", Kind::Copied), ("featureValue", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "VNPixelBufferObservation",
        parent: "VNObservation",
        properties: &[("featureName", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNSaliencyImageObservation",
        parent: "VNPixelBufferObservation",
        properties: &[("salientObjects", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNHorizonObservation",
        parent: "VNObservation",
        properties: &[("angle", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "VNImageAlignmentObservation",
        parent: "VNObservation",
        ..BARE
    },
    Described {
        name: "VNImageTranslationAlignmentObservation",
        parent: "VNImageAlignmentObservation",
        ..BARE
    },
    Described {
        name: "VNImageHomographicAlignmentObservation",
        parent: "VNImageAlignmentObservation",
        ..BARE
    },
    Described {
        name: "VNFeaturePrintObservation",
        parent: "VNObservation",
        ..BARE
    },
    Described {
        name: "VNContoursObservation",
        parent: "VNObservation",
        ..BARE
    },
    Described {
        name: "VNRecognizedPointsObservation",
        parent: "VNObservation",
        of_object: &[
            ("availableKeys", Answer::EmptyList),
            ("availableGroupKeys", Answer::EmptyList),
            (
                "recognizedPointForKey:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Point not available"),
            ),
            (
                "recognizedPointsForGroupKey:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Group not available"),
            ),
            (
                "keypointsMultiArrayAndReturnError:",
                Answer::Fails(0, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Keypoints not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNHumanBodyPoseObservation",
        parent: "VNRecognizedPointsObservation",
        of_object: &[
            ("availableJointNames", Answer::EmptyList),
            ("availableJointsGroupNames", Answer::EmptyList),
            (
                "recognizedPointForJointName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
            (
                "recognizedPointsForJointsGroupName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint group not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNHumanHandPoseObservation",
        parent: "VNRecognizedPointsObservation",
        properties: &[("chirality", Kind::Whole(0))],
        of_object: &[
            ("availableJointNames", Answer::EmptyList),
            ("availableJointsGroupNames", Answer::EmptyList),
            (
                "recognizedPointForJointName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
            (
                "recognizedPointsForJointsGroupName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint group not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNAnimalBodyPoseObservation",
        parent: "VNRecognizedPointsObservation",
        of_object: &[
            ("availableJointNames", Answer::EmptyList),
            ("availableJointGroupNames", Answer::EmptyList),
            (
                "recognizedPointForJointName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
            (
                "recognizedPointsForJointsGroupName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint group not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNRecognizedPoints3DObservation",
        parent: "VNObservation",
        of_object: &[
            ("availableKeys", Answer::EmptyList),
            ("availableGroupKeys", Answer::EmptyList),
            (
                "recognizedPointForKey:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Point not available"),
            ),
            (
                "recognizedPointsForGroupKey:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Group not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNHumanBodyPose3DObservation",
        parent: "VNRecognizedPoints3DObservation",
        properties: &[("bodyHeight", Kind::Single(0.0)), ("heightEstimation", Kind::Whole(0))],
        of_object: &[
            ("availableJointNames", Answer::EmptyList),
            ("availableJointsGroupNames", Answer::EmptyList),
            (
                "recognizedPointForJointName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
            (
                "recognizedPointsForJointsGroupName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint group not available"),
            ),
            (
                "pointInImageForJointName:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
            ("parentJointNameForJointName:", Answer::Nothing),
            (
                "getCameraRelativePosition:forJointName:error:",
                Answer::Fails(2, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Joint not available"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNHumanObservation",
        parent: "VNDetectedObjectObservation",
        properties: &[("upperBodyOnly", Kind::Flag(false))],
        ..BARE
    },
    Described {
        name: "VNInstanceMaskObservation",
        parent: "VNObservation",
        properties: &[("allInstances", Kind::Strong)],
        of_object: &[
            (
                "generateMaskForInstances:error:",
                Answer::Fails(1, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Mask unavailable"),
            ),
            (
                "generateScaledMaskForImageForInstances:fromRequestHandler:error:",
                Answer::Fails(2, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Mask unavailable"),
            ),
            (
                "generateMaskedImageOfInstances:fromRequestHandler:croppedToInstancesExtent:error:",
                Answer::Fails(3, "com.apple.vis", ERROR_DATA_UNAVAILABLE, "Mask unavailable"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "VNTrajectoryObservation",
        parent: "VNObservation",
        properties: &[
            ("detectedPoints", Kind::Copied),
            ("projectedPoints", Kind::Copied),
            ("movingAverageRadius", Kind::Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "VNImageAestheticsScoresObservation",
        parent: "VNObservation",
        properties: &[("overallScore", Kind::Single(0.0)), ("isUtility", Kind::Flag(false))],
        ..BARE
    },
];

//! ImageCaptureCore (`IC*`), VisionKit (`VNDocumentCamera*`), and SensitiveContentAnalysis (`SC*`).
//!
//! Used by `crate::apple::register`. Uses `core_data::string`, `graphics::geometry`,
//! `shared::{counted, described, object, properties}`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! Devices without external USB/PTP cameras, hardware scanners, document camera hardware, or
//! Apple's Sensitive Content ML service report the documented unavailable/disabled state.
//!
//! Main parts, in order: error constants, ImageCaptureCore class table, VisionKit and
//! SensitiveContentAnalysis tables, `register`, and struct/delegate helpers.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{describe, Answer, Described, Kind, Told, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const IC_ERROR_DOMAIN: &str = "com.apple.ImageCaptureCore";
/// `ICReturnDeviceCouldNotBeOpened` (-9922).
const IC_ERROR_UNAVAILABLE: isize = -9922;
const IC_DENIED: Told = Failure(IC_ERROR_DOMAIN, IC_ERROR_UNAVAILABLE, "No capture device is available");
const SC_ERROR_DOMAIN: &str = "SCSensitivityAnalyzerErrorDomain";
/// `SCSensitivityAnalyzerErrorUnavailable` (1).
const SC_UNAVAILABLE: Told = Failure(SC_ERROR_DOMAIN, 1, "Sensitive content analysis is unavailable");

const IMAGE_CAPTURE_CLASSES: &[Described] = &[
    Described {
        name: "ICDeviceBrowser",
        properties: &[
            ("delegate", Kind::Weak),
            ("browsing", Kind::Flag(false)),
            ("suspended", Kind::Flag(false)),
            ("browsedDeviceTypeMask", Kind::Whole(0)),
            ("contentsAuthorizationStatus", Kind::Text("ICAuthorizationStatusDenied")),
            ("controlAuthorizationStatus", Kind::Text("ICAuthorizationStatusDenied")),
        ],
        of_object: &[
            ("devices", Answer::EmptyList),
            ("preferredDevice", Answer::Nothing),
            ("start", Answer::Set("browsing", 1)),
            ("stop", Answer::Set("browsing", 0)),
            (
                "requestContentsAuthorizationWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0)]),
            ),
            (
                "requestControlAuthorizationWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0)]),
            ),
            (
                "resetContentsAuthorizationWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0)]),
            ),
            (
                "resetControlAuthorizationWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0)]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "ICDevice",
        properties: &[
            ("delegate", Kind::Weak),
            ("type", Kind::Whole(0)),
            ("capabilities", Kind::Copied),
            ("name", Kind::Copied),
            ("productKind", Kind::Copied),
            ("icon", Kind::Strong),
            ("systemSymbolName", Kind::Copied),
            ("transportType", Kind::Copied),
            ("UUIDString", Kind::Copied),
            ("locationDescription", Kind::Copied),
            ("hasOpenSession", Kind::Flag(false)),
            ("userData", Kind::Strong),
            ("modulePath", Kind::Copied),
            ("moduleVersion", Kind::Copied),
            ("serialNumberString", Kind::Copied),
            ("remote", Kind::Flag(false)),
        ],
        of_object: &[
            ("requestOpenSession", Answer::Nothing),
            ("requestOpenSessionWithOptions:completion:", Answer::Tell(1, &[IC_DENIED])),
            ("requestCloseSession", Answer::Nothing),
            ("requestCloseSessionWithOptions:completion:", Answer::Tell(1, &[Told::Whole(0)])),
            ("requestYield", Answer::Nothing),
            ("requestEject", Answer::Nothing),
            ("requestEjectWithCompletion:", Answer::Tell(0, &[IC_DENIED])),
            (
                "requestSendMessage:outData:maxReturnedDataSize:sendMessageDelegate:didSendMessageSelector:contextInfo:",
                Answer::Nothing,
            ),
        ],
        ..BARE
    },
    Described {
        name: "ICCameraItem",
        properties: &[
            ("device", Kind::Weak),
            ("parentFolder", Kind::Weak),
            ("name", Kind::Copied),
            ("UTI", Kind::Copied),
            ("fileSystemPath", Kind::Copied),
            ("locked", Kind::Flag(false)),
            ("raw", Kind::Flag(false)),
            ("inTemporaryStore", Kind::Flag(false)),
            ("creationDate", Kind::Copied),
            ("modificationDate", Kind::Copied),
            ("thumbnail", Kind::Strong),
            ("metadata", Kind::Copied),
            ("userData", Kind::Strong),
            ("ptpObjectHandle", Kind::Whole(0)),
            ("addedAfterContentCatalogCompleted", Kind::Flag(false)),
            ("wasAddedAfterContentCatalogCompleted", Kind::Flag(false)),
        ],
        of_object: &[
            ("requestThumbnail", Answer::Nothing),
            ("requestMetadata", Answer::Nothing),
            ("flushThumbnailCache", Answer::Nothing),
            ("flushMetadataCache", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "ICCameraFolder",
        parent: "ICCameraItem",
        of_object: &[("contents", Answer::EmptyList)],
        ..BARE
    },
    Described {
        name: "ICCameraFile",
        parent: "ICCameraItem",
        properties: &[
            ("width", Kind::Whole(0)),
            ("height", Kind::Whole(0)),
            ("originalFilename", Kind::Copied),
            ("createdFilename", Kind::Copied),
            ("fileSize", Kind::Whole(0)),
            ("orientation", Kind::Whole(1)),
            ("duration", Kind::Real(0.0)),
            ("highFramerate", Kind::Flag(false)),
            ("timeLapse", Kind::Flag(false)),
            ("firstPicked", Kind::Flag(false)),
            ("originatingAssetID", Kind::Copied),
            ("groupUUID", Kind::Copied),
            ("relatedUUID", Kind::Copied),
            ("burstUUID", Kind::Copied),
            ("burstFavorite", Kind::Flag(false)),
            ("burstPicked", Kind::Flag(false)),
            ("sidecarFiles", Kind::Copied),
            ("pairedRawImage", Kind::Strong),
            ("fingerprint", Kind::Copied),
        ],
        of_class: &[("fingerprintForFileAtURL:", Answer::Nothing)],
        of_object: &[
            (
                "requestThumbnailDataWithOptions:completion:",
                Answer::Tell(1, &[Told::Whole(0), IC_DENIED]),
            ),
            (
                "requestMetadataDictionaryWithOptions:completion:",
                Answer::Tell(1, &[Told::Whole(0), IC_DENIED]),
            ),
            (
                "requestDownloadWithOptions:completion:",
                Answer::Tell(1, &[Told::Whole(0), IC_DENIED]),
            ),
            (
                "requestReadDataAtOffset:length:completion:",
                Answer::Tell(2, &[Told::Whole(0), IC_DENIED]),
            ),
            (
                "requestSecurityScopedURLWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0), IC_DENIED]),
            ),
            (
                "requestFingerprintWithCompletion:",
                Answer::Tell(0, &[Told::Whole(0), IC_DENIED]),
            ),
        ],
    },
    Described {
        name: "ICCameraDevice",
        parent: "ICDevice",
        properties: &[
            ("contentCatalogPercentCompleted", Kind::Whole(100)),
            ("contents", Kind::Copied),
            ("mediaFiles", Kind::Copied),
            ("ejectable", Kind::Flag(false)),
            ("locked", Kind::Flag(false)),
            ("accessRestrictedAppleDevice", Kind::Flag(false)),
            ("iCloudPhotosEnabled", Kind::Flag(false)),
            ("mountPoint", Kind::Copied),
            ("mediaPresentation", Kind::Whole(0)),
            ("batteryLevelAvailable", Kind::Flag(false)),
            ("batteryLevel", Kind::Whole(0)),
            ("timeOffset", Kind::Real(0.0)),
            ("tetheredCaptureEnabled", Kind::Flag(false)),
        ],
        of_object: &[
            ("filesOfType:", Answer::EmptyList),
            ("requestDeleteFiles:", Answer::Nothing),
            (
                "requestDeleteFiles:deleteFailed:completion:",
                Answer::Tell(2, &[Told::Whole(0), IC_DENIED]),
            ),
            ("cancelDelete", Answer::Nothing),
            (
                "requestDownloadFile:options:downloadDelegate:didDownloadSelector:contextInfo:",
                Answer::Nothing,
            ),
            ("cancelDownload", Answer::Nothing),
            ("requestSyncClock", Answer::Nothing),
            ("requestEnableTethering", Answer::Nothing),
            ("requestDisableTethering", Answer::Nothing),
            ("requestTakePicture", Answer::Nothing),
            (
                "requestUploadFile:options:uploadDelegate:didUploadSelector:contextInfo:",
                Answer::Nothing,
            ),
            (
                "requestReadDataFromFile:atOffset:length:readDelegate:didReadDataSelector:contextInfo:",
                Answer::Nothing,
            ),
            (
                "requestSendPTPCommand:outData:sendCommandDelegate:didSendCommandSelector:contextInfo:",
                Answer::Nothing,
            ),
            (
                "requestSendPTPCommand:outData:completion:",
                Answer::Tell(2, &[Told::Whole(0), Told::Whole(0), IC_DENIED]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerBandData",
        properties: &[
            ("fullImageWidth", Kind::Whole(0)),
            ("fullImageHeight", Kind::Whole(0)),
            ("bitsPerPixel", Kind::Whole(8)),
            ("bitsPerComponent", Kind::Whole(8)),
            ("numComponents", Kind::Whole(3)),
            ("bigEndian", Kind::Flag(false)),
            ("pixelDataType", Kind::Whole(0)),
            ("colorSyncProfilePath", Kind::Copied),
            ("bytesPerRow", Kind::Whole(0)),
            ("dataStartRow", Kind::Whole(0)),
            ("dataNumRows", Kind::Whole(0)),
            ("dataSize", Kind::Whole(0)),
            ("dataBuffer", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFeature",
        properties: &[
            ("type", Kind::Whole(0)),
            ("internalName", Kind::Copied),
            ("humanReadableName", Kind::Copied),
            ("tooltip", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFeatureEnumeration",
        parent: "ICScannerFeature",
        properties: &[
            ("currentValue", Kind::Strong),
            ("defaultValue", Kind::Strong),
            ("values", Kind::Copied),
            ("menuItemLabels", Kind::Copied),
            ("menuItemLabelsTooltips", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFeatureRange",
        parent: "ICScannerFeature",
        properties: &[
            ("currentValue", Kind::Real(0.0)),
            ("defaultValue", Kind::Real(0.0)),
            ("minValue", Kind::Real(0.0)),
            ("maxValue", Kind::Real(1.0)),
            ("stepSize", Kind::Real(0.1)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFeatureBoolean",
        parent: "ICScannerFeature",
        properties: &[("value", Kind::Flag(false))],
        ..BARE
    },
    Described {
        name: "ICScannerFeatureTemplate",
        parent: "ICScannerFeature",
        properties: &[("targets", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "ICScannerFunctionalUnit",
        properties: &[
            ("type", Kind::Whole(0)),
            ("pixelDataType", Kind::Whole(1)),
            ("supportedBitDepths", Kind::Strong),
            ("bitDepth", Kind::Whole(8)),
            ("supportedMeasurementUnits", Kind::Strong),
            ("measurementUnit", Kind::Whole(0)),
            ("supportedResolutions", Kind::Strong),
            ("preferredResolutions", Kind::Strong),
            ("resolution", Kind::Whole(300)),
            ("nativeXResolution", Kind::Whole(300)),
            ("nativeYResolution", Kind::Whole(300)),
            ("supportedScaleFactors", Kind::Strong),
            ("preferredScaleFactors", Kind::Strong),
            ("scaleFactor", Kind::Whole(100)),
            ("templates", Kind::Copied),
            ("vendorFeatures", Kind::Copied),
            ("scanAreaOrientation", Kind::Whole(1)),
            ("acceptsThresholdForBlackAndWhiteScanning", Kind::Flag(false)),
            ("usesThresholdForBlackAndWhiteScanning", Kind::Flag(false)),
            ("defaultThresholdForBlackAndWhiteScanning", Kind::Whole(128)),
            ("thresholdForBlackAndWhiteScanning", Kind::Whole(128)),
            ("state", Kind::Whole(1)),
            ("scanInProgress", Kind::Flag(false)),
            ("scanProgressPercentDone", Kind::Real(0.0)),
            ("canPerformOverviewScan", Kind::Flag(false)),
            ("overviewScanInProgress", Kind::Flag(false)),
            ("overviewImage", Kind::Strong),
            ("overviewResolution", Kind::Whole(72)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFunctionalUnitFlatbed",
        parent: "ICScannerFunctionalUnit",
        properties: &[
            ("supportedDocumentTypes", Kind::Strong),
            ("documentType", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFunctionalUnitPositiveTransparency",
        parent: "ICScannerFunctionalUnit",
        properties: &[
            ("supportedDocumentTypes", Kind::Strong),
            ("documentType", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFunctionalUnitNegativeTransparency",
        parent: "ICScannerFunctionalUnit",
        properties: &[
            ("supportedDocumentTypes", Kind::Strong),
            ("documentType", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerFunctionalUnitDocumentFeeder",
        parent: "ICScannerFunctionalUnit",
        properties: &[
            ("supportedDocumentTypes", Kind::Strong),
            ("documentType", Kind::Whole(0)),
            ("supportsDuplexScanning", Kind::Flag(false)),
            ("duplexScanningEnabled", Kind::Flag(false)),
            ("documentLoaded", Kind::Flag(false)),
            ("oddPageOrientation", Kind::Whole(1)),
            ("evenPageOrientation", Kind::Whole(1)),
            ("reverseFeederPageOrder", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "ICScannerDevice",
        parent: "ICDevice",
        properties: &[
            ("availableFunctionalUnitTypes", Kind::Copied),
            ("selectedFunctionalUnit", Kind::Strong),
            ("transferMode", Kind::Whole(0)),
            ("maxMemoryBandSize", Kind::Whole(0)),
            ("downloadsDirectory", Kind::Copied),
            ("documentName", Kind::Copied),
            ("documentUTI", Kind::Copied),
            ("defaultUsername", Kind::Copied),
        ],
        of_object: &[
            ("requestOpenSessionWithCredentials:password:", Answer::Nothing),
            ("requestSelectFunctionalUnit:", Answer::Nothing),
            ("requestOverviewScan", Answer::Nothing),
            ("requestScan", Answer::Nothing),
            ("cancelScan", Answer::Nothing),
        ],
        ..BARE
    },
];

const VISION_KIT_AND_SCA: &[Described] = &[
    Described {
        name: "VNDocumentCameraScan",
        properties: &[("title", Kind::Copied), ("pageCount", Kind::Whole(0))],
        of_object: &[("imageOfPageAtIndex:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "VNDocumentCameraViewController",
        parent: "UIViewController",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[("isSupported", Answer::Whole(0))],
        of_object: &[(
            "gamebridgeAnswerShown",
            Answer::Close("delegate", "documentCameraViewControllerDidCancel:", Told::Whole(0)),
        )],
    },
    Described {
        name: "SCSensitivityAnalysis",
        properties: &[
            ("sensitive", Kind::Flag(false)),
            ("shouldInterruptVideo", Kind::Flag(false)),
            ("shouldMuteAudio", Kind::Flag(false)),
            ("shouldIndicateSensitivity", Kind::Flag(false)),
            ("detectedTypes", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "SCSensitivityAnalyzer",
        properties: &[("analysisPolicy", Kind::Whole(0))],
        of_object: &[
            (
                "analyzeImageFile:completionHandler:",
                Answer::Tell(1, &[Told::Whole(0), SC_UNAVAILABLE]),
            ),
            (
                "analyzeCGImage:completionHandler:",
                Answer::Tell(1, &[Told::Whole(0), SC_UNAVAILABLE]),
            ),
            (
                "analyzeVideoFile:completionHandler:",
                Answer::Tell(1, &[Told::Whole(0), SC_UNAVAILABLE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "SCVideoStreamAnalyzer",
        properties: &[("analysis", Kind::Strong), ("analysisChangedHandler", Kind::Whole(0))],
        of_object: &[
            (
                "initWithParticipantUUID:streamDirection:error:",
                Answer::Fails(2, SC_ERROR_DOMAIN, 1, "Sensitive content video analysis is unavailable"),
            ),
            ("analyzePixelBuffer:", Answer::Nothing),
            (
                "beginAnalysisOfDecompressionSession:error:",
                Answer::Fails(1, SC_ERROR_DOMAIN, 1, "Sensitive content video analysis is unavailable"),
            ),
            (
                "beginAnalysisOfCaptureDeviceInput:error:",
                Answer::Fails(1, SC_ERROR_DOMAIN, 1, "Sensitive content video analysis is unavailable"),
            ),
            ("endAnalysis", Answer::Nothing),
            ("continueStream", Answer::Nothing),
        ],
        ..BARE
    },
];

/// Registers ImageCaptureCore, VisionKit, and SensitiveContentAnalysis classes and symbols.
pub fn register(registry: &mut Registry) {
    registry.data(
        "SCSensitiveContentTypeSexuallyExplicit",
        leak(string::make("SCSensitiveContentTypeSexuallyExplicit")),
    );
    registry.data(
        "SCSensitiveContentTypeGoreOrViolence",
        leak(string::make("SCSensitiveContentTypeGoreOrViolence")),
    );

    describe(IMAGE_CAPTURE_CLASSES);
    describe(VISION_KIT_AND_SCA);

    let unit = runtime::class_named("ICScannerFunctionalUnit");
    methods(
        unit,
        &[
            ("physicalSize", zero_size as usize),
            ("documentSize", zero_size as usize),
            ("scanArea", read_scan_area as usize),
            ("setScanArea:", write_scan_area as usize),
        ],
    );

    let analyzer = runtime::class_named("SCSensitivityAnalyzer");
    class_methods(analyzer, &[("new", new_analyzer as usize)]);
}

extern "C" fn zero_size(_: Id, _: Sel) -> Size {
    Size::default()
}

extern "C" fn read_scan_area(this: Id, _: Sel) -> Rect {
    Rect::new(
        property_get(this, "scanX").map_or(0.0, f64::from_bits),
        property_get(this, "scanY").map_or(0.0, f64::from_bits),
        property_get(this, "scanW").map_or(0.0, f64::from_bits),
        property_get(this, "scanH").map_or(0.0, f64::from_bits),
    )
}

extern "C" fn write_scan_area(this: Id, _: Sel, rect: Rect) {
    property_set(this, "scanX", rect.origin.x.to_bits());
    property_set(this, "scanY", rect.origin.y.to_bits());
    property_set(this, "scanW", rect.size.width.to_bits());
    property_set(this, "scanH", rect.size.height.to_bits());
}

extern "C" fn new_analyzer(class: Class, _: Sel) -> Id {
    runtime::alloc_instance(class)
}

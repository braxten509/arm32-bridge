"""Static ABI classification tables for `tools/generate_ios32_wrappers.py`.

Used only by `tools/generate_ios32_wrappers.py` to separate non-object host handles, bridged
Apple object references, fixed-layout C structs, out-parameter struct pointers, and hand-written
override exclusions from the AST walking logic.

Main parts, in order: handle and object-prefix sets, by-value and out-pointer struct maps,
identical-layout struct sets, constant export tables, and skipped/override function lists.
"""

from __future__ import annotations

# Non-object host handle typedefs (must cross as Handle / HandleOut, never Obj).
HANDLE_TYPEDEFS = {
    "AUGraph",
    "AudioComponent",
    "AudioComponentInstance",
    "AudioConverterRef",
    "AudioFileID",
    "AudioFileStreamID",
    "AudioQueueProcessingTapRef",
    "AudioQueueRef",
    "AudioQueueTimelineRef",
    "AudioUnit",
    "ExtAudioFileRef",
    "MusicDeviceComponent",
    "MusicEventIterator",
    "MusicPlayer",
    "MusicSequence",
    "MusicTrack",
    "SCNetworkReachabilityRef",
    "SCDynamicStoreRef",
    "SCPreferencesRef",
    "SSLContextRef",
}

# Prefixes for bridged Apple object typedefs (`*Ref`) that live in the ObjC/CF object table.
OBJECT_REF_PREFIXES = (
    "AB",
    "CF",
    "CG",
    "CM",
    "CT",
    "CV",
    "Sec",
)

# Value-type struct typedefs mapped directly to 32-bit `Param`/`Return` markers.
BY_VALUE_STRUCTS = {
    "CATransform3D": "Transform3D",
    "CGAffineTransform": "Transform",
    "CGPoint": "Point",
    "CGRect": "Rect",
    "CGSize": "Size",
    "CFRange": "CfRange",
    "CLLocationCoordinate2D": "Coord2D",
    "CMTime": "MediaTime",
    "CMTimeRange": "MediaTimeRange",
    "CMVideoDimensions": "VideoDimensions",
    "CFUUIDBytes": "UuidBytes",
    "MKCoordinateRegion": "MapRect",
    "MKCoordinateSpan": "Coord2D",
    "MKMapPoint": "Coord2D",
    "MKMapRect": "MapRect",
    "UIEdgeInsets": "EdgeInsets",
    "UIOffset": "Offset",
}

# Out-pointer struct typedefs mapped to in-out `Param` markers when non-const and singular.
OUT_STRUCT_POINTERS = {
    "CGAffineTransform": "TransformOut",
    "CGPoint": "PointOut",
    "CGRect": "RectOut",
    "CGSize": "SizeOut",
    "CFRange": "RangeOut",
    "CFStreamError": "StreamErrorOut",
}

# Structs with identical 32-bit and 64-bit byte layout whose pointers pass through directly.
IDENTICAL_LAYOUT_STRUCTS = {
    "AudioBuffer",
    "AudioChannelDescription",
    "AudioChannelLayout",
    "AudioClassDescription",
    "AudioComponentDescription",
    "AudioFilePacketTableInfo",
    "AudioFileRegion",
    "AudioFileRegionList",
    "AudioFormatListItem",
    "AudioFramePacketTranslation",
    "AudioPanningInfo",
    "AudioQueueLevelMeterState",
    "AudioStreamBasicDescription",
    "AudioStreamPacketDescription",
    "AudioTimeStamp",
    "AudioUnitParameterEvent",
    "CABarBeatTime",
    "CFGregorianDate",
    "CFGregorianUnits",
    "CFSwappedFloat32",
    "CFSwappedFloat64",
    "CFUUIDBytes",
    "CLLocationCoordinate2D",
    "CMTime",
    "CMTimeMapping",
    "CMTimeRange",
    "CMVideoDimensions",
    "ExtendedNoteOnEvent",
    "ExtendedTempoEvent",
    "MIDIChannelMessage",
    "MIDIMetaEvent",
    "MIDINoteMessage",
    "MIDIRawData",
    "MKCoordinateRegion",
    "MKCoordinateSpan",
    "MKMapPoint",
    "MKMapRect",
    "MKMapSize",
    "MusicDeviceNoteParams",
    "MusicEventUserData",
    "ParameterEvent",
    "SMPTETime",
}

# Fixed-layout struct constants exported by byte copy (`bytes_constant`).
BYTES_CONSTANTS = {
    "CMTime": (24, 4),
    "CMTimeRange": (48, 4),
    "CMTimeMapping": (96, 4),
}

# Geometry struct constants exported by float-converting `struct_constant::<T>`.
GEOMETRY_CONSTANTS = {
    "CATransform3D": "Transform3D",
    "CGAffineTransform": "Transform",
    "CGPoint": "Point",
    "CGRect": "Rect",
    "CGSize": "Size",
    "UIEdgeInsets": "[f64; 4]",
}

# Post-iOS-6.1 object string constants that our 64-bit host implements and 32-bit games may import.
EXTRA_OBJECT_CONSTANTS = (
    "SKStoreProductParameterAffiliateToken",
    "SKStoreProductParameterCampaignToken",
    "SKStoreProductParameterProviderToken",
    "kAudioSession_AudioRouteKey_ChannelDescriptions",
    "kAudioSession_AudioRouteKey_Name",
    "kAudioSession_AudioRouteKey_UID",
    "kAudioSession_ChannelDescriptionKey_ID",
    "kAudioSession_ChannelDescriptionKey_Name",
    "kAudioSession_DataSourceDescriptionKey_AvailableMicrophonePolarPatterns",
    "kAudioSession_DataSourceDescriptionKey_ID",
    "kAudioSession_DataSourceDescriptionKey_MicrophoneOrientation",
    "kAudioSession_DataSourceDescriptionKey_MicrophoneRegion",
    "kAudioSession_DataSourceDescriptionKey_Name",
    "kAudioSession_DataSourceDescriptionKey_SelectedMicrophonePolarPattern",
    "kAudioSession_RouteAttributesKey_ID",
    "kAudioSession_RouteAttributesKey_Sources",
    "kAudioSession_RouteAttributesKey_Type",
    "kAudioSession_RouteGroupDescriptionKey_ID",
    "kAudioSession_RouteGroupDescriptionKey_Routes",
    "kCTBaselineAttributeName",
    "kCTFontDesignLanguagesAttribute",
    "kCTFontDownloadableAttribute",
    "kCTFontFeatureSelectorNameIDKey",
    "kCTFontFeatureTypeNameIDKey",
    "kCTFontQuickdrawEncodingKey",
    "kCTFontQuickdrawFamilyIdentifierKey",
    "kCTFontQuickdrawFamilyNameKey",
    "kCTFontQuickdrawStyleKey",
    "kCTFontReferenceURLAttribute",
    "kCTFontSearchDomainAttribute",
    "kCTFontSystemPrefix",
    "kCTFrameHangingDescendersAttributeName",
    "kCTFrameIntegerLineMetricsAttributeName",
    "kCTIntegerMetricsAttributeName",
    "kCTRenderingStyleAttributeName",
    "kCVPixelBufferMetalCompatibilityKey",
    "kSecAttrSynchronizable",
    "kSecTrustInfoExtendedValidationKey",
)

# CoreFoundation collection functions whose `const void *` values/keys are bridged objects.
CF_OBJECT_COLLECTION_PREFIXES = (
    "CFArray",
    "CFBag",
    "CFDictionary",
    "CFSet",
    "CFTree",
)

# Parameter name fragments that signal a counted array pointer rather than a single out-value.
ARRAY_PARAMETER_HINTS = (
    "advances",
    "bboxes",
    "boxes",
    "colors",
    "components",
    "glyphs",
    "keys",
    "lengths",
    "locations",
    "points",
    "positions",
    "rects",
    "segments",
    "stops",
    "transforms",
    "values",
)

# Framework functions that are not applicable or have special custom handling elsewhere.
SKIPPED_FUNCTIONS = {
    "AudioQueueNewInput",
    "AudioQueueNewOutput",
    "AudioQueueAddPropertyListener",
    "AudioQueueRemovePropertyListener",
    "AudioQueueAllocateBuffer",
    "AudioQueueAllocateBufferWithPacketDescriptions",
    "AudioQueueFreeBuffer",
    "AudioQueueEnqueueBuffer",
    "AudioQueueEnqueueBufferWithParameters",
    "AudioQueueOfflineRender",
    "AudioFileOpenWithCallbacks",
    "CFReadStreamSetClient",
    "CFWriteStreamSetClient",
    "CGDataProviderCreateDirect",
    "CGDataProviderCreateSequential",
    "CGDataProviderCreateWithData",
    "CVPixelBufferCreateWithBytes",
    "CVPixelBufferCreateWithPlanarBytes",
    "CVPixelBufferGetBaseAddress",
    "CVPixelBufferGetBaseAddressOfPlane",
    "CVPixelBufferLockBaseAddress",
    "CVPixelBufferUnlockBaseAddress",
    "CVPixelBufferRelease",
    "CVBufferRelease",
    "CVOpenGLESTextureCacheCreateTextureFromImage",
    "CMBlockBufferGetDataPointer",
    "CMAudioFormatDescriptionGetStreamBasicDescription",
    "NSGetUncaughtExceptionHandler",
    "NSSetUncaughtExceptionHandler",
    "NSLog",
    "NSLogv",
    "UIApplicationMain",
}

# Specific CFNetwork / CoreVideo functions where `const void *` / `CFTypeRef` is a Handle.
HANDLE_RETURN_OVERRIDES: dict[str, str] = {}

SKIPPED_FRAMEWORK_FOLDERS = (
    "/OpenGLES.framework/",
    "/OpenAL.framework/",
    "/Accelerate.framework/",
)

// The extra facts kept with a media format, as a list of keys and values.
//
// Used by games that build or read video and audio format descriptions.
// Uses CoreFoundation property lists.
//
// Main parts, in order: the list, its keys, and reading it as a collection.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription {
    public struct Extensions: @unchecked Sendable {
        var entries: [CFString: CFPropertyList]

        public init() { entries = [:] }

        public init(base: [CFString: CFPropertyList]?) { entries = base ?? [:] }

        public subscript(key: Key) -> Value? {
            get { entries[key.rawValue].map { Value($0) } }
            set { entries[key.rawValue] = newValue?.propertyListRepresentation }
        }

        public subscript(key: CFString) -> CFPropertyList? {
            get { entries[key] }
            set { entries[key] = newValue }
        }

        var dictionary: CFDictionary? {
            entries.isEmpty ? nil : entries as NSDictionary as CFDictionary
        }

        init(dictionary: CFDictionary?) {
            entries = (dictionary as NSDictionary?) as? [CFString: CFPropertyList] ?? [:]
        }
    }
}

extension CMFormatDescription.Extensions {
    public struct Key: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let originalCompressionSettings =
            Key(rawValue: kCMFormatDescriptionExtension_OriginalCompressionSettings)
        public static let sampleDescriptionExtensionAtoms =
            Key(rawValue: kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms)
        public static let verbatimSampleDescription =
            Key(rawValue: kCMFormatDescriptionExtension_VerbatimSampleDescription)
        public static let verbatimISOSampleEntry = Key(rawValue: kCMFormatDescriptionExtension_VerbatimISOSampleEntry)
        public static let formatName = Key(rawValue: kCMFormatDescriptionExtension_FormatName)
        public static let depth = Key(rawValue: kCMFormatDescriptionExtension_Depth)
        public static let cleanAperture = Key(rawValue: kCMFormatDescriptionExtension_CleanAperture)
        public static let fieldCount = Key(rawValue: kCMFormatDescriptionExtension_FieldCount)
        public static let fieldDetail = Key(rawValue: kCMFormatDescriptionExtension_FieldDetail)
        public static let pixelAspectRatio = Key(rawValue: kCMFormatDescriptionExtension_PixelAspectRatio)
        public static let colorPrimaries = Key(rawValue: kCMFormatDescriptionExtension_ColorPrimaries)
        public static let transferFunction = Key(rawValue: kCMFormatDescriptionExtension_TransferFunction)
        public static let gammaLevel = Key(rawValue: kCMFormatDescriptionExtension_GammaLevel)
        public static let yCbCrMatrix = Key(rawValue: kCMFormatDescriptionExtension_YCbCrMatrix)
        public static let fullRangeVideo = Key(rawValue: kCMFormatDescriptionExtension_FullRangeVideo)
        public static let iccProfile = Key(rawValue: kCMFormatDescriptionExtension_ICCProfile)
        public static let bytesPerRow = Key(rawValue: kCMFormatDescriptionExtension_BytesPerRow)
        public static let chromaLocationTopField = Key(rawValue: kCMFormatDescriptionExtension_ChromaLocationTopField)
        public static let chromaLocationBottomField =
            Key(rawValue: kCMFormatDescriptionExtension_ChromaLocationBottomField)
        public static let conformsToMPEG2VideoProfile =
            Key(rawValue: kCMFormatDescriptionConformsToMPEG2VideoProfile)
        public static let temporalQuality = Key(rawValue: kCMFormatDescriptionExtension_TemporalQuality)
        public static let spatialQuality = Key(rawValue: kCMFormatDescriptionExtension_SpatialQuality)
        public static let version = Key(rawValue: kCMFormatDescriptionExtension_Version)
        public static let revisionLevel = Key(rawValue: kCMFormatDescriptionExtension_RevisionLevel)
        public static let vendor = Key(rawValue: kCMFormatDescriptionExtension_Vendor)
        public static let alphaChannelMode = Key(rawValue: kCMFormatDescriptionExtension_AlphaChannelMode)
        public static let containsAlphaChannel = Key(rawValue: kCMFormatDescriptionExtension_ContainsAlphaChannel)
        public static let bitsPerComponent = Key(rawValue: kCMFormatDescriptionExtension_BitsPerComponent)
    }
}

extension CMFormatDescription.Extensions: Collection {
    public struct Index: @unchecked Sendable {
        let position: Int
    }

    public var startIndex: Index { Index(position: 0) }
    public var endIndex: Index { Index(position: entries.count) }

    public subscript(position: Index) -> (key: CFString, value: CFPropertyList) {
        let key = sortedKeys[position.position]
        return (key, entries[key]!)
    }

    public func index(after i: Index) -> Index { Index(position: i.position + 1) }

    private var sortedKeys: [CFString] {
        entries.keys.sorted { ($0 as String) < ($1 as String) }
    }
}

extension CMFormatDescription.Extensions.Index: Comparable, Hashable {
    public static func == (lhs: Self, rhs: Self) -> Bool { lhs.position == rhs.position }
    public static func < (lhs: Self, rhs: Self) -> Bool { lhs.position < rhs.position }
    public func hash(into hasher: inout Hasher) { hasher.combine(position) }
}

extension CMFormatDescription.Extensions: Hashable {
    public static func == (lhs: Self, rhs: Self) -> Bool {
        (lhs.entries as NSDictionary).isEqual(rhs.entries as NSDictionary)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine((entries as NSDictionary).hash)
    }
}

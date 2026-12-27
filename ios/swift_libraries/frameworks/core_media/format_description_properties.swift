// Reading what a media format description says.
//
// Used by games that look at tracks and sample buffers.
// Uses CoreMedia's format description calls.
//
// Main parts, in order: kind and extensions, audio facts, video facts, time code facts.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription {
    public static var typeID: CFTypeID { CMFormatDescriptionGetTypeID() }

    public func equalTo(
        _ otherFormatDescription: CMFormatDescription,
        extensionKeysToIgnore: [CMFormatDescription.Extensions.Key] = [],
        sampleDescriptionExtensionAtomKeysToIgnore: [String] = []
    ) -> Bool {
        CMFormatDescriptionEqualIgnoringExtensionKeys(
            self, otherFormatDescription: otherFormatDescription,
            extensionKeysToIgnore: extensionKeysToIgnore.map { $0.rawValue } as CFArray,
            sampleDescriptionExtensionAtomKeysToIgnore: sampleDescriptionExtensionAtomKeysToIgnore as CFArray)
    }

    public var mediaType: MediaType { MediaType(rawValue: CMFormatDescriptionGetMediaType(self)) }

    public var mediaSubType: MediaSubType { MediaSubType(rawValue: CMFormatDescriptionGetMediaSubType(self)) }

    public var extensions: Extensions {
        Extensions(dictionary: CMFormatDescriptionGetExtensions(self))
    }

    public static func == (lhs: CMFormatDescription, rhs: CMFormatDescription) -> Bool {
        CMFormatDescriptionEqual(lhs, otherFormatDescription: rhs)
    }

    public var audioStreamBasicDescription: AudioStreamBasicDescription? {
        CMAudioFormatDescriptionGetStreamBasicDescription(self)?.pointee
    }

    public func withMagicCookie<R>(_ body: (UnsafeRawBufferPointer?) throws -> R) rethrows -> R {
        var size = 0
        guard let cookie = CMAudioFormatDescriptionGetMagicCookie(self, sizeOut: &size) else {
            return try body(nil)
        }
        return try body(UnsafeRawBufferPointer(start: cookie, count: size))
    }

    public var magicCookie: Data? {
        withMagicCookie { bytes in bytes.map { Data($0) } }
    }

    public var audioChannelLayout: ManagedAudioChannelLayout? {
        var size = 0
        guard let layout = CMAudioFormatDescriptionGetChannelLayout(self, sizeOut: &size) else { return nil }
        return ManagedAudioChannelLayout(
            channelDescriptions: Array(AudioChannelLayout.UnsafePointer(layout)))
    }

    public var audioFormatList: [AudioFormatListItem] {
        var size = 0
        guard let list = CMAudioFormatDescriptionGetFormatList(self, sizeOut: &size) else { return [] }
        return Array(UnsafeBufferPointer(start: list, count: size / MemoryLayout<AudioFormatListItem>.stride))
    }

    public var richestDecodableFormat: AudioFormatListItem? {
        CMAudioFormatDescriptionGetRichestDecodableFormat(self)?.pointee
    }

    public var mostCompatibleFormat: AudioFormatListItem? {
        CMAudioFormatDescriptionGetMostCompatibleFormat(self)?.pointee
    }

    public var dimensions: CMVideoDimensions { CMVideoFormatDescriptionGetDimensions(self) }

    public func presentationDimensions(
        usePixelAspectRatio: Bool = true, useCleanAperture: Bool = true
    ) -> CGSize {
        CMVideoFormatDescriptionGetPresentationDimensions(
            self, usePixelAspectRatio: usePixelAspectRatio, useCleanAperture: useCleanAperture)
    }

    public func cleanAperture(originIsAtTopLeft: Bool) -> CGRect {
        CMVideoFormatDescriptionGetCleanAperture(self, originIsAtTopLeft: originIsAtTopLeft)
    }
}

extension CMFormatDescription {
    public struct EqualityMask: OptionSet, Sendable {
        public let rawValue: CMAudioFormatDescriptionMask

        public init(rawValue: CMAudioFormatDescriptionMask) { self.rawValue = rawValue }

        public static let streamBasicDescription = EqualityMask(rawValue: 1)
        public static let magicCookie = EqualityMask(rawValue: 2)
        public static let channelLayout = EqualityMask(rawValue: 4)
        public static let extensions = EqualityMask(rawValue: 8)
        public static let all = EqualityMask(rawValue: 15)
    }

    public func equalTo(
        _ otherFormatDescription: CMAudioFormatDescription, equalityMask: EqualityMask = .all
    ) -> (Bool, equalityMask: EqualityMask) {
        var matched: CMAudioFormatDescriptionMask = 0
        let equal = CMAudioFormatDescriptionEqual(
            self, otherFormatDescription: otherFormatDescription,
            equalityMask: equalityMask.rawValue, equalityMaskOut: &matched)
        return (equal, EqualityMask(rawValue: matched))
    }
}

extension CMFormatDescription {
    public struct ParameterSetCollection: RandomAccessCollection, Sendable {
        let sets: [Data]

        public var startIndex: Int { 0 }
        public var endIndex: Int { sets.count }
        public subscript(position: Int) -> Data { sets[position] }
    }

    private func parameterSet(
        at index: Int, _ pointer: inout UnsafePointer<UInt8>?, _ size: inout Int, _ count: inout Int,
        _ headerLength: inout Int32
    ) -> OSStatus {
        if mediaSubType.rawValue == MediaSubType.hevc.rawValue {
            return CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                self, parameterSetIndex: index, parameterSetPointerOut: &pointer, parameterSetSizeOut: &size,
                parameterSetCountOut: &count, nalUnitHeaderLengthOut: &headerLength)
        }
        return CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            self, parameterSetIndex: index, parameterSetPointerOut: &pointer, parameterSetSizeOut: &size,
            parameterSetCountOut: &count, nalUnitHeaderLengthOut: &headerLength)
    }

    public var parameterSets: ParameterSetCollection {
        var sets: [Data] = []
        var pointer: UnsafePointer<UInt8>?
        var size = 0
        var count = 1
        var headerLength: Int32 = 0
        while sets.count < count {
            guard parameterSet(at: sets.count, &pointer, &size, &count, &headerLength) == 0, let bytes = pointer
            else { break }
            sets.append(Data(bytes: bytes, count: size))
        }
        return ParameterSetCollection(sets: sets)
    }

    public var nalUnitHeaderLength: Int? {
        var pointer: UnsafePointer<UInt8>?
        var size = 0
        var count = 0
        var headerLength: Int32 = 0
        let status = parameterSet(at: 0, &pointer, &size, &count, &headerLength)
        return status == 0 ? Int(headerLength) : nil
    }
}

extension CMFormatDescription {
    public struct TimeCode: Sendable {
        public struct Flag: OptionSet, Sendable {
            public let rawValue: UInt32

            public init(rawValue: UInt32) { self.rawValue = rawValue }

            public static let dropFrame = Flag(rawValue: 1)
            public static let twentyFourHourMax = Flag(rawValue: 2)
            public static let negTimesOK = Flag(rawValue: 4)
        }
    }

    public var frameDuration: CMTime { CMTimeCodeFormatDescriptionGetFrameDuration(self) }

    public var frameQuanta: UInt32 { CMTimeCodeFormatDescriptionGetFrameQuanta(self) }

    public var timeCodeFlags: TimeCode.Flag {
        TimeCode.Flag(rawValue: CMTimeCodeFormatDescriptionGetTimeCodeFlags(self))
    }

    public var identifiers: [String] {
        CMMetadataFormatDescriptionGetIdentifiers(self) as? [String] ?? []
    }

    public func keyWithLocalID(_ localKeyID: OSType) -> [String: CFPropertyList]? {
        CMMetadataFormatDescriptionGetKeyWithLocalID(self, localKeyID: localKeyID) as? [String: CFPropertyList]
    }
}

extension _CMFormatDescriptionInitTrampoline {
    public init(
        timeCodeFormatType: CMFormatDescription.MediaSubType, frameDuration: CMTime, frameQuanta: Int,
        flags: CMFormatDescription.TimeCode.Flag, extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        var result: CMFormatDescription?
        try checkMediaStatus(CMTimeCodeFormatDescriptionCreate(
            allocator: kCFAllocatorDefault, timeCodeFormatType: timeCodeFormatType.rawValue,
            frameDuration: frameDuration, frameQuanta: UInt32(frameQuanta), flags: flags.rawValue,
            extensions: extensions?.dictionary, formatDescriptionOut: &result))
        self.init(referencing: result!)
    }
}

// Small labelled facts about media, such as which eye or layer a picture is for.
//
// Used by games that handle stereo or layered video.
// Uses only Swift values; the category codes match the ones media files carry.
//
// Main parts, in order: the tag, the typed tag, the known categories, searching tags, tagged buffers.

import CoreVideo
@_exported import CoreMedia

public class CMTag: Equatable, CustomStringConvertible, @unchecked Sendable {
    public typealias RawCategory = FourCharCode

    public enum Value: Sendable, Equatable {
        case int64(Int64)
        case float64(Float64)
        case osType(OSType)
        case flags(UInt64)
    }

    public final let rawCategory: RawCategory
    public final let rawTagValue: Value

    public init(rawCategory: RawCategory, rawTagValue: Value) {
        self.rawCategory = rawCategory
        self.rawTagValue = rawTagValue
    }

    public func value<T: Sendable>(onlyIfMatching category: CMTypedTag<T>.Category) -> T? {
        rawCategory == category.rawCategory ? category.value(for: rawTagValue) : nil
    }

    public static func == (lhs: CMTag, rhs: CMTag) -> Bool {
        lhs.rawCategory == rhs.rawCategory && lhs.rawTagValue == rhs.rawTagValue
    }

    public var description: String {
        let bytes = [24, 16, 8, 0].map { UInt8(truncatingIfNeeded: rawCategory >> $0) }
        return "category:'\(String(decoding: bytes, as: UTF8.self))' value:\(rawTagValue)"
    }
}

public class CMTypedTag<TypedValue: Sendable>: CMTag, @unchecked Sendable {
    public struct Category: Sendable {
        public let rawCategory: RawCategory
        let read: @Sendable (CMTag.Value) -> TypedValue?
        let write: @Sendable (TypedValue) -> CMTag.Value

        public init(
            rawCategory: RawCategory, valueForTagValue: @escaping @Sendable (CMTag.Value) -> TypedValue?,
            tagValueForValue: @escaping @Sendable (TypedValue) -> CMTag.Value
        ) {
            self.rawCategory = rawCategory
            read = valueForTagValue
            write = tagValueForValue
        }

        public func value(for tagValue: CMTag.Value) -> TypedValue? { read(tagValue) }

        public func tagValue(for value: TypedValue) -> CMTag.Value { write(value) }
    }

    public final let category: Category

    public var value: TypedValue { category.value(for: rawTagValue)! }

    public init(category: Category, value: TypedValue) {
        self.category = category
        super.init(rawCategory: category.rawCategory, rawTagValue: category.tagValue(for: value))
    }
}

private func codeCategory<T: RawRepresentable & Sendable>(
    _ rawCategory: FourCharCode
) -> CMTypedTag<T>.Category where T.RawValue == UInt32 {
    CMTypedTag<T>.Category(rawCategory: rawCategory, valueForTagValue: { tagValue in
        guard case .osType(let code) = tagValue else { return nil }
        return T(rawValue: code)
    }, tagValueForValue: { .osType($0.rawValue) })
}

private func numberCategory(_ rawCategory: FourCharCode) -> CMTypedTag<Int64>.Category {
    CMTypedTag<Int64>.Category(rawCategory: rawCategory, valueForTagValue: { tagValue in
        guard case .int64(let number) = tagValue else { return nil }
        return number
    }, tagValueForValue: { .int64($0) })
}

extension CMTypedTag.Category {
    public static var mediaType: CMTypedTag<CMFormatDescription.MediaType>.Category {
        codeCategory(0x6D646961)
    }

    public static var mediaSubType: CMTypedTag<CMFormatDescription.MediaSubType>.Category {
        codeCategory(0x6D737562)
    }

    public static var trackID: CMTypedTag<CMPersistentTrackID>.Category {
        CMTypedTag<CMPersistentTrackID>.Category(rawCategory: 0x7472616B, valueForTagValue: { tagValue in
            guard case .int64(let number) = tagValue else { return nil }
            return CMPersistentTrackID(truncatingIfNeeded: number)
        }, tagValueForValue: { .int64(Int64($0)) })
    }

    public static var channelID: CMTypedTag<Int64>.Category { numberCategory(0x7663686E) }

    public static var videoLayerID: CMTypedTag<Int64>.Category { numberCategory(0x766C6179) }

    public static var pixelFormat: CMTypedTag<OSType>.Category {
        CMTypedTag<OSType>.Category(rawCategory: 0x70697866, valueForTagValue: { tagValue in
            guard case .osType(let code) = tagValue else { return nil }
            return code
        }, tagValueForValue: { .osType($0) })
    }
}

extension CMTag {
    public static func mediaType(
        _ value: CMFormatDescription.MediaType
    ) -> CMTypedTag<CMFormatDescription.MediaType> {
        CMTypedTag(category: CMTypedTag<CMFormatDescription.MediaType>.Category.mediaType, value: value)
    }

    public static func mediaSubType(
        _ value: CMFormatDescription.MediaSubType
    ) -> CMTypedTag<CMFormatDescription.MediaSubType> {
        CMTypedTag(category: CMTypedTag<CMFormatDescription.MediaSubType>.Category.mediaSubType, value: value)
    }

    public static func trackID(_ value: CMPersistentTrackID) -> CMTypedTag<CMPersistentTrackID> {
        CMTypedTag(category: CMTypedTag<CMPersistentTrackID>.Category.trackID, value: value)
    }

    public static func channelID(_ value: Int64) -> CMTypedTag<Int64> {
        CMTypedTag(category: CMTypedTag<Int64>.Category.channelID, value: value)
    }

    public static func videoLayerID(_ value: Int64) -> CMTypedTag<Int64> {
        CMTypedTag(category: CMTypedTag<Int64>.Category.videoLayerID, value: value)
    }

    public static func pixelFormat(_ value: OSType) -> CMTypedTag<OSType> {
        CMTypedTag(category: CMTypedTag<OSType>.Category.pixelFormat, value: value)
    }
}

extension Sequence where Element: CMTag {
    public func filter<T: Sendable>(matchingCategory category: CMTypedTag<T>.Category) -> [CMTypedTag<T>] {
        compactMap { $0 as? CMTypedTag<T> }.filter { $0.rawCategory == category.rawCategory }
    }

    public func firstValue<T: Sendable>(matchingCategory category: CMTypedTag<T>.Category) -> T? {
        for tag in self {
            if let value = tag.value(onlyIfMatching: category) { return value }
        }
        return nil
    }

    public func first<T: Sendable>(matchingCategory category: CMTypedTag<T>.Category) -> CMTypedTag<T>? {
        filter(matchingCategory: category).first
    }
}

public struct CMTaggedBuffer: CustomStringConvertible {
    public enum Buffer {
        case sampleBuffer(CMSampleBuffer)
        case pixelBuffer(CVPixelBuffer)
    }

    public let tags: [CMTag]
    public let buffer: Buffer

    public init(tags: [CMTag], buffer: Buffer) {
        self.tags = tags
        self.buffer = buffer
    }

    public init(tags: [CMTag], sampleBuffer: CMSampleBuffer) {
        self.init(tags: tags, buffer: .sampleBuffer(sampleBuffer))
    }

    public init(tags: [CMTag], pixelBuffer: CVPixelBuffer) {
        self.init(tags: tags, buffer: .pixelBuffer(pixelBuffer))
    }

    public var description: String {
        "CMTaggedBuffer(tags: \(tags), buffer: \(buffer))"
    }
}

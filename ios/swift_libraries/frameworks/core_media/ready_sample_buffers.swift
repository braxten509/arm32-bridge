// Sample buffers as Swift values that say in their type what they hold, and are ready to be read.
//
// Used by games that record, play or process media in the newer way.
// Uses CoreMedia's sample buffer calls and the tagged group helpers.
//
// Main parts, in order: kinds of content, the buffer, then what each kind of content adds.

import CoreVideo
import Foundation
@_exported import CoreMedia

/// A value read from a buffer's dictionary, which nobody changes, so it may cross threads.
private func sendableValue(_ value: Any) -> any Sendable {
    unsafeBitCast(value, to: (any Sendable).self)
}

extension CMSampleBuffer {
    public enum ContentType: Sendable, Hashable {
        case markerOnly
        case sampleReference
        case dataBuffer
        case pixelBuffer
        case taggedBuffers
    }

    public protocol Content: Sendable {}

    public protocol MultiSampleContent: CMSampleBuffer.Content {}

    public protocol ContentWithFormatDescription: CMSampleBuffer.Content {}

    public enum DynamicContent: Sendable, CMSampleBuffer.MultiSampleContent {
        case markerOnly
        case sampleReference(CMSampleDataReference)
        case dataBuffer(CMReadOnlyDataBlockBuffer)
        case pixelBuffer(CVReadOnlyPixelBuffer)
        case taggedBuffers([CMTaggedDynamicBuffer])
    }

    public var contentType: ContentType {
        if CMSampleBufferGetDataBuffer(self) != nil { return .dataBuffer }
        if CMSampleBufferGetImageBuffer(self) != nil { return .pixelBuffer }
        if !taggedContents(of: self).isEmpty { return .taggedBuffers }
        return attachment(kCMSampleBufferAttachmentKey_SampleReferenceURL) == nil ? .markerOnly : .sampleReference
    }

    func attachment(_ key: CFString) -> AnyObject? {
        CMGetAttachment(self, key: key, attachmentModeOut: nil) as AnyObject?
    }

    var sampleReference: CMSampleDataReference? {
        guard let location = attachment(kCMSampleBufferAttachmentKey_SampleReferenceURL) as? URL else { return nil }
        let offset = attachment(kCMSampleBufferAttachmentKey_SampleReferenceByteOffset) as? NSNumber
        return CMSampleDataReference(containerLocation: location, byteOffset: offset?.intValue ?? 0)
    }

    var dynamicContent: DynamicContent {
        if let data = CMSampleBufferGetDataBuffer(self) {
            return .dataBuffer(CMReadOnlyDataBlockBuffer(unsafeBlockBuffer: data))
        }
        if let image = CMSampleBufferGetImageBuffer(self) {
            return .pixelBuffer(CVReadOnlyPixelBuffer(unsafeBuffer: image))
        }
        let tagged = taggedContents(of: self)
        if !tagged.isEmpty { return .taggedBuffers(tagged.map { CMTaggedDynamicBuffer(unsafeBuffer: $0) }) }
        if let reference = sampleReference { return .sampleReference(reference) }
        return .markerOnly
    }

    /// A separate buffer with the same content, which can be changed on its own.
    func separateCopy() -> CMSampleBuffer {
        var made: CMSampleBuffer?
        CMSampleBufferCreateCopy(allocator: kCFAllocatorDefault, sampleBuffer: self, sampleBufferOut: &made)
        return made ?? self
    }
}

public struct CMSampleDataReference: Sendable, Hashable, CMSampleBuffer.MultiSampleContent,
    CMSampleBuffer.ContentWithFormatDescription {
    public var containerLocation: URL
    public var byteOffset: Int

    public init(containerLocation: URL, byteOffset: Int) {
        self.containerLocation = containerLocation
        self.byteOffset = byteOffset
    }
}

extension Never: CMSampleBuffer.Content {}

extension Array: CMSampleBuffer.Content, CMSampleBuffer.ContentWithFormatDescription
where Element == CMTaggedDynamicBuffer {}

extension CMReadOnlyDataBlockBuffer: CMSampleBuffer.MultiSampleContent, CMSampleBuffer.ContentWithFormatDescription {}

extension CVReadOnlyPixelBuffer: CMSampleBuffer.ContentWithFormatDescription {}

public struct CMReadySampleBuffer<Content>: @unchecked Sendable where Content: CMSampleBuffer.Content {
    var sample: CMSampleBuffer

    init(wrapping sample: CMSampleBuffer) { self.sample = sample }

    public var contentType: CMSampleBuffer.ContentType { sample.contentType }

    public func withUnsafeSampleBuffer<R: ~Copyable>(
        _ body: (CMSampleBuffer) throws -> sending R
    ) rethrows -> sending R {
        try body(sample)
    }

    @_disfavoredOverload
    public var formatDescription: CMFormatDescription? { CMSampleBufferGetFormatDescription(sample) }

    public var duration: CMTime { CMSampleBufferGetDuration(sample) }

    public var presentationTimeStamp: CMTime { CMSampleBufferGetPresentationTimeStamp(sample) }

    public var decodeTimeStamp: CMTime { CMSampleBufferGetDecodeTimeStamp(sample) }

    public var outputDuration: CMTime { CMSampleBufferGetOutputDuration(sample) }

    public var outputPresentationTimeStamp: CMTime {
        get { CMSampleBufferGetOutputPresentationTimeStamp(sample) }
        set {
            sample = sample.separateCopy()
            CMSampleBufferSetOutputPresentationTimeStamp(sample, newValue: newValue)
        }
    }

    public var outputDecodeTimeStamp: CMTime { CMSampleBufferGetOutputDecodeTimeStamp(sample) }

    /// Moves every sample so that the first is shown and lasts as told.
    mutating func retime(start: CMTime? = nil, length: CMTime? = nil) {
        var timing = CMSampleTimingInfo(
            duration: length ?? duration, presentationTimeStamp: start ?? presentationTimeStamp,
            decodeTimeStamp: decodeTimeStamp
        )
        var made: CMSampleBuffer?
        CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault, sampleBuffer: sample, sampleTimingEntryCount: 1,
            sampleTimingArray: &timing, sampleBufferOut: &made
        )
        sample = made ?? sample
    }
}

extension CMReadySampleBuffer where Content: CMSampleBuffer.ContentWithFormatDescription {
    public var formatDescription: CMFormatDescription {
        get { CMSampleBufferGetFormatDescription(sample)! }
        set {
            // The format is fixed once a buffer is made, so a changed format makes a new buffer.
            var timing = CMSampleTimingInfo(
                duration: duration, presentationTimeStamp: presentationTimeStamp, decodeTimeStamp: decodeTimeStamp
            )
            var made: CMSampleBuffer?
            if let data = CMSampleBufferGetDataBuffer(sample) {
                CMSampleBufferCreateReady(
                    allocator: kCFAllocatorDefault, dataBuffer: data, formatDescription: newValue,
                    sampleCount: CMSampleBufferGetNumSamples(sample), sampleTimingEntryCount: 1,
                    sampleTimingArray: &timing, sampleSizeEntryCount: 0, sampleSizeArray: nil,
                    sampleBufferOut: &made
                )
            } else if let image = CMSampleBufferGetImageBuffer(sample) {
                CMSampleBufferCreateReadyWithImageBuffer(
                    allocator: kCFAllocatorDefault, imageBuffer: image, formatDescription: newValue,
                    sampleTiming: &timing, sampleBufferOut: &made
                )
            }
            sample = made ?? sample
        }
    }
}

extension CMReadySampleBuffer where Content: CMSampleBuffer.MultiSampleContent {
    public var sampleCount: Int { CMSampleBufferGetNumSamples(sample) }

    public var sampleProperties: CMSampleBuffer.SamplePropertiesCollection {
        get {
            let attachments = sample.sampleAttachments
            return CMSampleBuffer.SamplePropertiesCollection((0..<sampleCount).map { index in
                var timing = CMSampleTimingInfo(
                    duration: .invalid, presentationTimeStamp: .invalid, decodeTimeStamp: .invalid
                )
                CMSampleBufferGetSampleTimingInfo(sample, at: index, timingInfoOut: &timing)
                var values: [String: any Sendable] = [:]
                if index < attachments.count {
                    for (key, value) in attachments[index] { values[key.rawValue as String] = sendableValue(value) }
                }
                return CMSampleBuffer.SampleProperties(
                    size: CMSampleBufferGetSampleSize(sample, at: index), timing: timing,
                    attachments: CMSampleBuffer.SampleAttachments(values)
                )
            })
        }
        _modify {
            var properties = self.sampleProperties
            yield &properties
            apply(properties)
        }
    }

    private mutating func apply(_ properties: CMSampleBuffer.SamplePropertiesCollection) {
        var timings = properties.map { $0.timing }
        var made: CMSampleBuffer?
        CMSampleBufferCreateCopyWithNewTiming(
            allocator: kCFAllocatorDefault, sampleBuffer: sample, sampleTimingEntryCount: timings.count,
            sampleTimingArray: &timings, sampleBufferOut: &made
        )
        sample = made ?? sample
        let attachments = sample.sampleAttachments
        for (index, properties) in properties.enumerated() where index < attachments.count {
            var slot = attachments[index]
            for (name, value) in properties.attachments.dictionaryRepresentation {
                slot[CMSampleBuffer.PerSampleAttachmentsDictionary.Key(rawValue: name as CFString)] = value
            }
        }
    }

    public var totalSampleSize: Int { CMSampleBufferGetTotalSampleSize(sample) }

    public var outputSampleTimings: CMSampleBuffer.TimingPerSample? {
        let count = sampleCount
        if count == 0 { return nil }
        var needed = 0
        CMSampleBufferGetOutputSampleTimingInfoArray(
            sample, entryCount: 0, arrayToFill: nil, entriesNeededOut: &needed
        )
        var timings = [CMSampleTimingInfo](repeating: CMSampleTimingInfo(), count: max(needed, 1))
        CMSampleBufferGetOutputSampleTimingInfoArray(
            sample, entryCount: timings.count, arrayToFill: &timings, entriesNeededOut: &needed
        )
        return .distinct(Array(timings.prefix(needed)))
    }

    public func splitSamples() -> [CMReadySampleBuffer<Content>] {
        (0..<sampleCount).compactMap { index in
            var made: CMSampleBuffer?
            CMSampleBufferCopySampleBufferForRange(
                allocator: kCFAllocatorDefault, sampleBuffer: sample,
                sampleRange: CFRange(location: index, length: 1), sampleBufferOut: &made
            )
            return made.map { CMReadySampleBuffer(wrapping: $0) }
        }
    }
}

extension CMReadySampleBuffer {
    public typealias Attachments = CVAttachmentAccess<CMSampleBufferAttachmentKeyDefinitions>

    public var attachments: Attachments {
        _read { yield Attachments(sample) }
        _modify {
            sample = sample.separateCopy()
            var access = Attachments(sample)
            yield &access
        }
    }

    /// The attachments of the first sample, which speak for a buffer holding one picture.
    var firstSampleAttachments: CMSampleBuffer.SampleAttachments {
        get {
            var values: [String: any Sendable] = [:]
            let all = sample.sampleAttachments
            if all.count > 0 {
                for (key, value) in all[0] { values[key.rawValue as String] = sendableValue(value) }
            }
            return CMSampleBuffer.SampleAttachments(values)
        }
        set {
            sample = sample.separateCopy()
            let all = sample.sampleAttachments
            if all.count == 0 { return }
            var slot = all[0]
            for (name, value) in newValue.dictionaryRepresentation {
                slot[CMSampleBuffer.PerSampleAttachmentsDictionary.Key(rawValue: name as CFString)] = value
            }
        }
    }
}

extension CMReadySampleBuffer where Content == CMSampleBuffer.DynamicContent {
    public init(unsafeBuffer: sending CMSampleBuffer) { self.init(wrapping: unsafeBuffer) }

    public init(_ other: CMReadySampleBuffer<some CMSampleBuffer.Content>) { self.init(wrapping: other.sample) }

    public var content: CMSampleBuffer.DynamicContent {
        get { sample.dynamicContent }
        set {
            switch newValue {
            case .markerOnly:
                sample = CMReadySampleBuffer<Never>(markerAt: presentationTimeStamp, duration: duration).sample
            case .sampleReference(let reference):
                if let format = formatDescription {
                    sample = CMReadySampleBuffer<CMSampleDataReference>(
                        sampleDataReference: reference, formatDescription: format, sampleProperties: []
                    ).sample
                }
            case .dataBuffer(let data):
                if let format = formatDescription {
                    sample = CMReadySampleBuffer<CMReadOnlyDataBlockBuffer>(
                        dataBuffer: data, formatDescription: format, sampleProperties: []
                    ).sample
                }
            case .pixelBuffer(let pixels):
                sample = CMReadySampleBuffer<CVReadOnlyPixelBuffer>(
                    pixelBuffer: pixels, presentationTimeStamp: presentationTimeStamp, duration: duration
                ).sample
            case .taggedBuffers(let tagged):
                sample = CMReadySampleBuffer<[CMTaggedDynamicBuffer]>(
                    taggedBuffers: tagged, presentationTimeStamp: presentationTimeStamp, duration: duration
                ).sample
            }
        }
    }
}

extension CMReadySampleBuffer where Content == Never {
    public init(unsafeMarkerOnlySampleBuffer unsafeBuffer: sending CMSampleBuffer) {
        self.init(wrapping: unsafeBuffer)
    }

    public init?(_ other: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        guard other.contentType == .markerOnly else { return nil }
        self.init(wrapping: other.sample)
    }

    public init(markerAt markerTime: CMTime, duration: CMTime = .invalid) {
        var timing = CMSampleTimingInfo(
            duration: duration, presentationTimeStamp: markerTime, decodeTimeStamp: .invalid
        )
        var made: CMSampleBuffer?
        CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: nil, formatDescription: nil, sampleCount: 0,
            sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 0, sampleSizeArray: nil,
            sampleBufferOut: &made
        )
        self.init(wrapping: made!)
    }

    public var markerTimeStamp: CMTime {
        get { CMSampleBufferGetPresentationTimeStamp(sample) }
        set { retime(start: newValue) }
    }

    public var duration: CMTime {
        get { CMSampleBufferGetDuration(sample) }
        set { retime(length: newValue) }
    }
}

extension CMReadySampleBuffer where Content == [CMTaggedDynamicBuffer] {
    public init(unsafeWithTaggedBuffers unsafeBuffer: sending CMSampleBuffer) { self.init(wrapping: unsafeBuffer) }

    public init?(_ other: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        guard other.contentType == .taggedBuffers else { return nil }
        self.init(wrapping: other.sample)
    }

    public init(
        taggedBuffers content: Content, formatDescription: CMTaggedBufferGroupFormatDescription? = nil,
        presentationTimeStamp: CMTime, duration: CMTime = .invalid
    ) {
        let raw = content.map { $0.taggedBuffer }
        let made = taggedGroupSample(
            raw, at: presentationTimeStamp, duration: duration, format: formatDescription
        )
        self.init(wrapping: made!)
    }

    public var content: [CMTaggedDynamicBuffer] {
        get { taggedContents(of: sample).map { CMTaggedDynamicBuffer(unsafeBuffer: $0) } }
        set {
            self = CMReadySampleBuffer(
                taggedBuffers: newValue, presentationTimeStamp: presentationTimeStamp, duration: duration
            )
        }
    }

    public var presentationTimeStamp: CMTime {
        get { CMSampleBufferGetPresentationTimeStamp(sample) }
        set { retime(start: newValue) }
    }

    public var duration: CMTime {
        get { CMSampleBufferGetDuration(sample) }
        set { retime(length: newValue) }
    }

    public var sampleAttachments: CMSampleBuffer.SampleAttachments {
        get { firstSampleAttachments }
        set { firstSampleAttachments = newValue }
    }
}

extension CMReadySampleBuffer where Content == CMReadOnlyDataBlockBuffer {
    public init(unsafeWithDataBuffer unsafeBuffer: sending CMSampleBuffer) { self.init(wrapping: unsafeBuffer) }

    public init?(_ other: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        guard other.contentType == .dataBuffer else { return nil }
        self.init(wrapping: other.sample)
    }

    public init(
        dataBuffer content: Content, formatDescription: CMFormatDescription,
        sampleProperties: CMSampleBuffer.SamplePropertiesCollection
    ) {
        var timings = sampleProperties.map { $0.timing }
        var sizes = sampleProperties.compactMap { $0.size }
        if sizes.count != sampleProperties.count { sizes = [] }
        var made: CMSampleBuffer?
        CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: content.block, formatDescription: formatDescription,
            sampleCount: sampleProperties.count, sampleTimingEntryCount: timings.count,
            sampleTimingArray: &timings, sampleSizeEntryCount: sizes.count, sampleSizeArray: &sizes,
            sampleBufferOut: &made
        )
        self.init(wrapping: made!)
        if !sampleProperties.isEmpty { self.sampleProperties = sampleProperties }
    }

    public init(
        audioDataBuffer content: Content, formatDescription: CMAudioFormatDescription, sampleCount: Int,
        presentationTimeStamp: CMTime
    ) {
        var made: CMSampleBuffer?
        CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault, dataBuffer: content.block, formatDescription: formatDescription,
            sampleCount: sampleCount, presentationTimeStamp: presentationTimeStamp, packetDescriptions: nil,
            sampleBufferOut: &made
        )
        self.init(wrapping: made!)
    }

    public init(
        compressedAudioDataBuffer content: Content, formatDescription: CMAudioFormatDescription,
        presentationTimeStamp: CMTime, packetDescriptions: [AudioStreamPacketDescription]
    ) {
        var made: CMSampleBuffer?
        CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault, dataBuffer: content.block, formatDescription: formatDescription,
            sampleCount: packetDescriptions.count, presentationTimeStamp: presentationTimeStamp,
            packetDescriptions: packetDescriptions, sampleBufferOut: &made
        )
        self.init(wrapping: made!)
    }

    public var content: CMReadOnlyDataBlockBuffer {
        get { CMReadOnlyDataBlockBuffer(unsafeBlockBuffer: CMSampleBufferGetDataBuffer(sample)!) }
        set {
            sample = sample.separateCopy()
            CMSampleBufferSetDataBuffer(sample, newValue: newValue.block)
        }
    }

    public var audioStreamPacketDescriptions: [AudioStreamPacketDescription]? {
        var pointer: UnsafePointer<AudioStreamPacketDescription>?
        var bytes = 0
        let status = CMSampleBufferGetAudioStreamPacketDescriptionsPtr(
            sample, packetDescriptionsPointerOut: &pointer, sizeOut: &bytes
        )
        guard status == 0, let start = pointer else { return nil }
        let count = bytes / MemoryLayout<AudioStreamPacketDescription>.stride
        return Array(UnsafeBufferPointer(start: start, count: count))
    }

    public func copyPCMData(
        fromRange range: Range<Int>, into bufferList: UnsafeMutablePointer<AudioBufferList>
    ) throws {
        try checkMediaStatus(CMSampleBufferCopyPCMDataIntoAudioBufferList(
            sample, at: Int32(range.lowerBound), frameCount: Int32(range.count), into: bufferList
        ))
    }
}

extension CMReadySampleBuffer where Content == CMSampleDataReference {
    public init(unsafeSampleDataReferenceBuffer unsafeBuffer: sending CMSampleBuffer) {
        self.init(wrapping: unsafeBuffer)
    }

    public init(
        sampleDataReference content: Content, formatDescription: CMFormatDescription,
        sampleProperties: CMSampleBuffer.SamplePropertiesCollection
    ) {
        var timings = sampleProperties.map { $0.timing }
        var sizes = sampleProperties.compactMap { $0.size }
        if sizes.count != sampleProperties.count { sizes = [] }
        var made: CMSampleBuffer?
        CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault, dataBuffer: nil, formatDescription: formatDescription,
            sampleCount: sampleProperties.count, sampleTimingEntryCount: timings.count,
            sampleTimingArray: &timings, sampleSizeEntryCount: sizes.count, sampleSizeArray: &sizes,
            sampleBufferOut: &made
        )
        self.init(wrapping: made!)
        self.content = content
    }

    public var content: CMSampleDataReference {
        get { sample.sampleReference! }
        set {
            sample = sample.separateCopy()
            CMSetAttachment(
                sample, key: kCMSampleBufferAttachmentKey_SampleReferenceURL,
                value: newValue.containerLocation as CFURL, attachmentMode: kCMAttachmentMode_ShouldPropagate
            )
            CMSetAttachment(
                sample, key: kCMSampleBufferAttachmentKey_SampleReferenceByteOffset,
                value: NSNumber(value: newValue.byteOffset), attachmentMode: kCMAttachmentMode_ShouldPropagate
            )
        }
    }
}

extension CMReadySampleBuffer where Content == CVReadOnlyPixelBuffer {
    public init(unsafeWithPixelBuffer unsafeBuffer: sending CMSampleBuffer) { self.init(wrapping: unsafeBuffer) }

    public init?(_ other: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        guard other.contentType == .pixelBuffer else { return nil }
        self.init(wrapping: other.sample)
    }

    public init(
        pixelBuffer content: Content, formatDescription: CMVideoFormatDescription? = nil,
        presentationTimeStamp: CMTime, duration: CMTime = .invalid
    ) {
        var timing = CMSampleTimingInfo(
            duration: duration, presentationTimeStamp: presentationTimeStamp, decodeTimeStamp: .invalid
        )
        var made: CMSampleBuffer?
        content.withUnsafeBuffer { pixels in
            var format = formatDescription
            if format == nil {
                CMVideoFormatDescriptionCreateForImageBuffer(
                    allocator: kCFAllocatorDefault, imageBuffer: pixels, formatDescriptionOut: &format
                )
            }
            CMSampleBufferCreateReadyWithImageBuffer(
                allocator: kCFAllocatorDefault, imageBuffer: pixels, formatDescription: format!,
                sampleTiming: &timing, sampleBufferOut: &made
            )
        }
        self.init(wrapping: made!)
    }

    public var content: CVReadOnlyPixelBuffer {
        get { CVReadOnlyPixelBuffer(unsafeBuffer: CMSampleBufferGetImageBuffer(sample)!) }
        set {
            self = CMReadySampleBuffer(
                pixelBuffer: newValue, presentationTimeStamp: presentationTimeStamp, duration: duration
            )
        }
    }

    public var presentationTimeStamp: CMTime {
        get { CMSampleBufferGetPresentationTimeStamp(sample) }
        set { retime(start: newValue) }
    }

    public var duration: CMTime {
        get { CMSampleBufferGetDuration(sample) }
        set { retime(length: newValue) }
    }

    public var sampleAttachments: CMSampleBuffer.SampleAttachments {
        get { firstSampleAttachments }
        set { firstSampleAttachments = newValue }
    }
}

public struct CMTaggedDynamicBuffer: @unchecked Sendable {
    public enum Content: Sendable {
        case pixelBuffer(CVReadOnlyPixelBuffer)
        case pixelSampleBuffer(CMReadySampleBuffer<CVReadOnlyPixelBuffer>)
        case dataSampleBuffer(CMReadySampleBuffer<CMReadOnlyDataBlockBuffer>)
    }

    public var tags: [CMTag]
    public var content: Content

    public init(tags: [CMTag], content: Content) {
        self.tags = tags
        self.content = content
    }

    public init(tags: [CMTag], content: CVReadOnlyPixelBuffer) {
        self.init(tags: tags, content: .pixelBuffer(content))
    }

    public init(tags: [CMTag], content: CMReadySampleBuffer<CVReadOnlyPixelBuffer>) {
        self.init(tags: tags, content: .pixelSampleBuffer(content))
    }

    public init(tags: [CMTag], content: CMReadySampleBuffer<CMReadOnlyDataBlockBuffer>) {
        self.init(tags: tags, content: .dataSampleBuffer(content))
    }
}

extension CMTaggedDynamicBuffer {
    public init(unsafeBuffer: sending CMTaggedBuffer) {
        switch unsafeBuffer.buffer {
        case .pixelBuffer(let pixels):
            self.init(tags: unsafeBuffer.tags, content: CVReadOnlyPixelBuffer(unsafeBuffer: pixels))
        case .sampleBuffer(let inner):
            if CMSampleBufferGetImageBuffer(inner) != nil {
                self.init(tags: unsafeBuffer.tags, content: .pixelSampleBuffer(.init(wrapping: inner)))
            } else {
                self.init(tags: unsafeBuffer.tags, content: .dataSampleBuffer(.init(wrapping: inner)))
            }
        }
    }

    var taggedBuffer: CMTaggedBuffer {
        switch content {
        case .pixelBuffer(let pixels):
            return pixels.withUnsafeBuffer { CMTaggedBuffer(tags: tags, pixelBuffer: $0) }
        case .pixelSampleBuffer(let ready):
            return CMTaggedBuffer(tags: tags, sampleBuffer: ready.sample)
        case .dataSampleBuffer(let ready):
            return CMTaggedBuffer(tags: tags, sampleBuffer: ready.sample)
        }
    }

    public func withUnsafeTaggedBuffer<R>(_ body: (CMTaggedBuffer) throws -> sending R) rethrows -> sending R {
        try body(taggedBuffer)
    }
}

extension Array where Element == CMTaggedDynamicBuffer {
    public func withUnsafeTaggedBuffers<R: ~Copyable>(
        _ body: ([CMTaggedBuffer]) throws -> sending R
    ) rethrows -> sending R {
        try body(map { $0.taggedBuffer })
    }
}

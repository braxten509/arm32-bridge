// Reading and changing what a sample buffer holds: its bytes, readiness and timing.
//
// Used by games that play or record media by hand.
// Uses CoreMedia's sample buffer calls.
//
// Main parts, in order: data, readiness, timing and sizes, one buffer for each sample.

import Foundation
@_exported import CoreMedia

extension CMSampleBuffer {
    public static var typeID: CFTypeID { CMSampleBufferGetTypeID() }

    public func setDataBuffer(_ dataBuffer: CMBlockBuffer) throws {
        try checkMediaStatus(CMSampleBufferSetDataBuffer(self, newValue: dataBuffer))
    }

    public var dataBuffer: CMBlockBuffer? { CMSampleBufferGetDataBuffer(self) }

    public var imageBuffer: CVImageBuffer? { CMSampleBufferGetImageBuffer(self) }

    public func setDataBuffer(
        fromAudioBufferList bufferList: UnsafePointer<AudioBufferList>,
        blockBufferMemoryAllocator: CFAllocator? = kCFAllocatorDefault, flags: Flags = []
    ) throws {
        try checkMediaStatus(CMSampleBufferSetDataBufferFromAudioBufferList(
            self, blockBufferAllocator: kCFAllocatorDefault,
            blockBufferMemoryAllocator: blockBufferMemoryAllocator, flags: flags.rawValue, bufferList: bufferList))
    }

    public func withAudioBufferList<R>(
        blockBufferMemoryAllocator: CFAllocator? = kCFAllocatorDefault, flags: Flags = [],
        body: (UnsafeMutableAudioBufferListPointer, CMBlockBuffer) throws -> R
    ) throws -> R {
        var needed = 0
        try checkMediaStatus(CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            self, bufferListSizeNeededOut: &needed, bufferListOut: nil, bufferListSize: 0,
            blockBufferAllocator: kCFAllocatorDefault, blockBufferMemoryAllocator: blockBufferMemoryAllocator,
            flags: flags.rawValue, blockBufferOut: nil))
        let bytes = UnsafeMutableRawPointer.allocate(byteCount: needed, alignment: 16)
        defer { bytes.deallocate() }
        let list = bytes.bindMemory(to: AudioBufferList.self, capacity: 1)
        var block: CMBlockBuffer?
        try checkMediaStatus(CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            self, bufferListSizeNeededOut: nil, bufferListOut: list, bufferListSize: needed,
            blockBufferAllocator: kCFAllocatorDefault, blockBufferMemoryAllocator: blockBufferMemoryAllocator,
            flags: flags.rawValue, blockBufferOut: &block))
        return try body(UnsafeMutableAudioBufferListPointer(list), block!)
    }

    public func withUnsafeAudioStreamPacketDescriptions<R>(
        _ body: (UnsafeBufferPointer<AudioStreamPacketDescription>) throws -> R
    ) throws -> R {
        var first: UnsafePointer<AudioStreamPacketDescription>?
        var size = 0
        try checkMediaStatus(CMSampleBufferGetAudioStreamPacketDescriptionsPtr(
            self, packetDescriptionsPointerOut: &first, sizeOut: &size))
        let count = size / MemoryLayout<AudioStreamPacketDescription>.stride
        return try withExtendedLifetime(self) {
            try body(UnsafeBufferPointer(start: first, count: count))
        }
    }

    public func audioStreamPacketDescriptions() throws -> [AudioStreamPacketDescription] {
        try withUnsafeAudioStreamPacketDescriptions { Array($0) }
    }

    public func copyPCMData(
        fromRange range: Range<Int>, into bufferList: UnsafeMutablePointer<AudioBufferList>
    ) throws {
        try checkMediaStatus(CMSampleBufferCopyPCMDataIntoAudioBufferList(
            self, at: Int32(range.lowerBound), frameCount: Int32(range.count), into: bufferList))
    }

    public enum DataReadiness: Hashable, Sendable {
        case notReady
        case ready
        case failed(OSStatus)
    }

    public var dataReadiness: DataReadiness {
        var status: OSStatus = 0
        if CMSampleBufferHasDataFailed(self, statusOut: &status) { return .failed(status) }
        return CMSampleBufferDataIsReady(self) ? .ready : .notReady
    }

    public func setDataReadiness(_ newValue: DataReadiness) throws {
        switch newValue {
        case .ready: try checkMediaStatus(CMSampleBufferSetDataReady(self))
        case .failed(let status): try checkMediaStatus(CMSampleBufferSetDataFailed(self, status: status))
        case .notReady: throw Error.invalidSampleData
        }
    }

    public func makeDataReady() throws {
        try checkMediaStatus(CMSampleBufferMakeDataReady(self))
    }

    public func trackDataReadiness(_ sampleBufferToTrack: CMSampleBuffer) throws {
        try checkMediaStatus(CMSampleBufferTrackDataReadiness(self, sampleBufferToTrack: sampleBufferToTrack))
    }

    public func invalidate() throws {
        try checkMediaStatus(CMSampleBufferInvalidate(self))
    }

    public func setInvalidateHandler(_ body: @escaping (CMSampleBuffer) throws -> Void) throws {
        try checkMediaStatus(CMSampleBufferSetInvalidateHandler(self) { buffer in
            try? body(buffer)
        })
    }

    public var isValid: Bool { CMSampleBufferIsValid(self) }

    public var numSamples: Int { CMSampleBufferGetNumSamples(self) }

    public var duration: CMTime { CMSampleBufferGetDuration(self) }

    public var presentationTimeStamp: CMTime { CMSampleBufferGetPresentationTimeStamp(self) }

    public var decodeTimeStamp: CMTime { CMSampleBufferGetDecodeTimeStamp(self) }

    public var outputDuration: CMTime { CMSampleBufferGetOutputDuration(self) }

    public var outputPresentationTimeStamp: CMTime { CMSampleBufferGetOutputPresentationTimeStamp(self) }

    public func setOutputPresentationTimeStamp(_ pts: CMTime) throws {
        try checkMediaStatus(CMSampleBufferSetOutputPresentationTimeStamp(self, newValue: pts))
    }

    public var outputDecodeTimeStamp: CMTime { CMSampleBufferGetOutputDecodeTimeStamp(self) }

    public func sampleTimingInfo(at sampleIndex: CMItemIndex) throws -> CMSampleTimingInfo {
        var timing = CMSampleTimingInfo()
        try checkMediaStatus(CMSampleBufferGetSampleTimingInfo(self, at: sampleIndex, timingInfoOut: &timing))
        return timing
    }

    public func sampleTimingInfos() throws -> [CMSampleTimingInfo] {
        try (0..<numSamples).map { try sampleTimingInfo(at: $0) }
    }

    // The output times differ from the stored ones by one shift of the presentation time.
    public func outputSampleTimingInfos() throws -> [CMSampleTimingInfo] {
        let shift = CMTimeSubtract(outputPresentationTimeStamp, presentationTimeStamp)
        return try sampleTimingInfos().map { timing in
            var moved = timing
            moved.presentationTimeStamp = CMTimeAdd(moved.presentationTimeStamp, shift)
            return moved
        }
    }

    public func sampleSize(at sampleIndex: Int) -> Int {
        CMSampleBufferGetSampleSize(self, at: sampleIndex)
    }

    public func sampleSizes() throws -> [Int] {
        (0..<numSamples).map { sampleSize(at: $0) }
    }

    public var totalSampleSize: Int { CMSampleBufferGetTotalSampleSize(self) }

    public var formatDescription: CMFormatDescription? { CMSampleBufferGetFormatDescription(self) }

    public struct SingleSampleBuffers: Sequence {
        public typealias Element = CMSampleBuffer

        let buffers: [CMSampleBuffer]

        public struct Iterator: IteratorProtocol {
            var rest: IndexingIterator<[CMSampleBuffer]>

            public mutating func next() -> CMSampleBuffer? { rest.next() }
        }

        public func makeIterator() -> Iterator { Iterator(rest: buffers.makeIterator()) }
    }

    public func singleSampleBuffers() throws -> SingleSampleBuffers {
        let buffers = try (0..<numSamples).map { index in
            try CMSampleBuffer(copying: self, forRange: index..<index + 1)
        }
        return SingleSampleBuffers(buffers: buffers)
    }
}

// Making sample buffers, one run of audio or video samples with its timing.
//
// Used by games that play or record media by hand.
// Uses CoreMedia's sample buffer calls.
//
// Main parts, in order: errors and flags, makers.

import Foundation
@_exported import CoreMedia

extension CMSampleBuffer {
    public struct Error: Sendable {
        public static let allocationFailed = mediaError(-12730)
        public static let requiredParameterMissing = mediaError(-12731)
        public static let alreadyHasDataBuffer = mediaError(-12732)
        public static let bufferNotReady = mediaError(-12733)
        public static let sampleIndexOutOfRange = mediaError(-12734)
        public static let bufferHasNoSampleSizes = mediaError(-12735)
        public static let bufferHasNoSampleTimingInfo = mediaError(-12736)
        public static let arrayTooSmall = mediaError(-12737)
        public static let invalidEntryCount = mediaError(-12738)
        public static let cannotSubdivide = mediaError(-12739)
        public static let sampleTimingInfoInvalid = mediaError(-12740)
        public static let invalidMediaTypeForOperation = mediaError(-12741)
        public static let invalidSampleData = mediaError(-12742)
        public static let invalidMediaFormat = mediaError(-12743)
        public static let invalidated = mediaError(-12744)
        public static let dataFailed = mediaError(-16750)
        public static let dataCanceled = mediaError(-16751)
    }

    public struct Flags: OptionSet, Sendable {
        public let rawValue: UInt32

        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let audioBufferListAssure16ByteAlignment = Flags(rawValue: 1)
    }
}

extension CMSampleTimingInfo: @unchecked Sendable, @retroactive Equatable {
    public static func == (lhs: CMSampleTimingInfo, rhs: CMSampleTimingInfo) -> Bool {
        lhs.duration == rhs.duration && lhs.decodeTimeStamp == rhs.decodeTimeStamp
            && lhs.presentationTimeStamp == rhs.presentationTimeStamp
    }
}

public protocol _CMSampleBufferInitTrampoline: _CMInitTrampoline where T == CMSampleBuffer {}

extension CMSampleBuffer: _CMSampleBufferInitTrampoline {
    public typealias T = CMSampleBuffer
}

private func made(_ call: (inout CMSampleBuffer?) -> OSStatus) throws -> CMSampleBuffer {
    var result: CMSampleBuffer?
    try checkMediaStatus(call(&result))
    guard let buffer = result else { throw CMSampleBuffer.Error.allocationFailed }
    return buffer
}

extension _CMSampleBufferInitTrampoline {
    public init(
        dataBuffer: CMBlockBuffer?, formatDescription: CMFormatDescription?, numSamples: CMItemCount,
        sampleTimings: [CMSampleTimingInfo], sampleSizes: [Int]
    ) throws {
        self.init(referencing: try made {
            CMSampleBufferCreateReady(
                allocator: kCFAllocatorDefault, dataBuffer: dataBuffer, formatDescription: formatDescription,
                sampleCount: numSamples, sampleTimingEntryCount: sampleTimings.count,
                sampleTimingArray: sampleTimings, sampleSizeEntryCount: sampleSizes.count,
                sampleSizeArray: sampleSizes, sampleBufferOut: &$0)
        })
    }

    public init(
        dataBuffer: CMBlockBuffer?, dataReady: Bool = false, formatDescription: CMFormatDescription?,
        numSamples: CMItemCount, sampleTimings: [CMSampleTimingInfo], sampleSizes: [Int],
        makeDataReadyHandler: @escaping CMSampleBufferMakeDataReadyHandler
    ) throws {
        self.init(referencing: try made {
            CMSampleBufferCreateWithMakeDataReadyHandler(
                kCFAllocatorDefault, dataBuffer, dataReady, formatDescription, numSamples,
                sampleTimings.count, sampleTimings, sampleSizes.count, sampleSizes, &$0,
                makeDataReadyHandler)
        })
    }

    public init(
        dataBuffer: CMBlockBuffer?, formatDescription: CMFormatDescription, numSamples: CMItemCount,
        presentationTimeStamp: CMTime, packetDescriptions: [AudioStreamPacketDescription]
    ) throws {
        self.init(referencing: try made {
            CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                allocator: kCFAllocatorDefault, dataBuffer: dataBuffer!, formatDescription: formatDescription,
                sampleCount: numSamples, presentationTimeStamp: presentationTimeStamp,
                packetDescriptions: packetDescriptions, sampleBufferOut: &$0)
        })
    }

    public init(
        dataBuffer: CMBlockBuffer?, dataReady: Bool = false, formatDescription: CMFormatDescription,
        numSamples: CMItemCount, presentationTimeStamp: CMTime,
        packetDescriptions: [AudioStreamPacketDescription],
        makeDataReadyHandler: @escaping CMSampleBufferMakeDataReadyHandler
    ) throws {
        self.init(referencing: try made {
            CMAudioSampleBufferCreateWithPacketDescriptionsAndMakeDataReadyHandler(
                kCFAllocatorDefault, dataBuffer, dataReady, formatDescription, numSamples,
                presentationTimeStamp, packetDescriptions, &$0, makeDataReadyHandler)
        })
    }

    public init(
        imageBuffer: CVImageBuffer, formatDescription: CMVideoFormatDescription, sampleTiming: CMSampleTimingInfo
    ) throws {
        var timing = sampleTiming
        self.init(referencing: try made {
            CMSampleBufferCreateReadyWithImageBuffer(
                allocator: kCFAllocatorDefault, imageBuffer: imageBuffer, formatDescription: formatDescription,
                sampleTiming: &timing, sampleBufferOut: &$0)
        })
    }

    public init(
        imageBuffer: CVImageBuffer, dataReady: Bool = false, formatDescription: CMVideoFormatDescription,
        sampleTiming: CMSampleTimingInfo, makeDataReadyHandler: @escaping CMSampleBufferMakeDataReadyHandler
    ) throws {
        var timing = sampleTiming
        self.init(referencing: try made {
            CMSampleBufferCreateForImageBufferWithMakeDataReadyHandler(
                kCFAllocatorDefault, imageBuffer, dataReady, formatDescription, &timing, &$0,
                makeDataReadyHandler)
        })
    }

    public init(copying sampleBuffer: CMSampleBuffer) throws {
        self.init(referencing: try made {
            CMSampleBufferCreateCopy(
                allocator: kCFAllocatorDefault, sampleBuffer: sampleBuffer, sampleBufferOut: &$0)
        })
    }

    public init(copying sampleBuffer: CMSampleBuffer, withNewTiming sampleTimings: [CMSampleTimingInfo]) throws {
        self.init(referencing: try made {
            CMSampleBufferCreateCopyWithNewTiming(
                allocator: kCFAllocatorDefault, sampleBuffer: sampleBuffer,
                sampleTimingEntryCount: sampleTimings.count, sampleTimingArray: sampleTimings, sampleBufferOut: &$0)
        })
    }

    public init(copying sampleBuffer: CMSampleBuffer, forRange range: Range<Int>) throws {
        self.init(referencing: try made {
            CMSampleBufferCopySampleBufferForRange(
                allocator: kCFAllocatorDefault, sampleBuffer: sampleBuffer,
                sampleRange: CFRange(location: range.lowerBound, length: range.count), sampleBufferOut: &$0)
        })
    }
}

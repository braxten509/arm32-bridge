// How a buffer queue reads the times, readiness and size of the buffers put in it.
//
// Used by games that make their own sample queues.
// Uses CoreMedia's buffer queue maker that takes blocks.
//
// Main parts, in order: the set of handlers, its builder, the two ready sets, making a queue.

import Darwin
import Foundation
@_exported import CoreMedia

extension CMBufferQueue {
    public struct Handlers: @unchecked Sendable {
        public let getDecodeTimeStamp: CMBufferGetTimeHandler?
        public let getPresentationTimeStamp: CMBufferGetTimeHandler?
        public let getDuration: CMBufferGetTimeHandler
        public let isDataReady: CMBufferGetBooleanHandler?
        public let compare: CMBufferCompareHandler?
        public let dataBecameReadyNotification: String?
        public let getSize: CMBufferGetSizeHandler?

        public struct Builder: @unchecked Sendable {
            public var dataBecameReadyNotification: String?
            var decodeTime: CMBufferGetTimeHandler?
            var presentationTime: CMBufferGetTimeHandler?
            var length: CMBufferGetTimeHandler?
            var ready: CMBufferGetBooleanHandler?
            var order: CMBufferCompareHandler?
            var size: CMBufferGetSizeHandler?

            public mutating func getDecodeTimeStamp(_ body: @escaping CMBufferGetTimeHandler) { decodeTime = body }

            public mutating func getPresentationTimeStamp(_ body: @escaping CMBufferGetTimeHandler) {
                presentationTime = body
            }

            public mutating func getDuration(_ body: @escaping CMBufferGetTimeHandler) { length = body }

            public mutating func isDataReady(_ body: @escaping CMBufferGetBooleanHandler) { ready = body }

            public mutating func compare(_ body: @escaping CMBufferCompareHandler) { order = body }

            public mutating func getSize(_ body: @escaping CMBufferGetSizeHandler) { size = body }
        }

        private init(_ builder: Builder) {
            getDecodeTimeStamp = builder.decodeTime
            getPresentationTimeStamp = builder.presentationTime
            // A queue must be able to add up durations, so an unset handler counts for nothing.
            getDuration = builder.length ?? { _ in .zero }
            isDataReady = builder.ready
            compare = builder.order
            dataBecameReadyNotification = builder.dataBecameReadyNotification
            getSize = builder.size
        }

        public init(withHandlers body: (inout Builder) -> Void) {
            var builder = Builder()
            body(&builder)
            self.init(builder)
        }

        public func withHandlers(_ body: (inout Builder) -> Void) -> Handlers {
            var builder = Builder(
                dataBecameReadyNotification: dataBecameReadyNotification, decodeTime: getDecodeTimeStamp,
                presentationTime: getPresentationTimeStamp, length: getDuration, ready: isDataReady,
                order: compare, size: getSize)
            body(&builder)
            return Handlers(builder)
        }

        private static func samples(
            _ presentationTime: @escaping @Sendable (CMSampleBuffer) -> CMTime, sorted: Bool
        ) -> Handlers {
            Handlers { builder in
                builder.getDecodeTimeStamp { CMSampleBufferGetDecodeTimeStamp($0 as! CMSampleBuffer) }
                builder.getPresentationTimeStamp { presentationTime($0 as! CMSampleBuffer) }
                builder.getDuration { CMSampleBufferGetDuration($0 as! CMSampleBuffer) }
                builder.isDataReady { CMSampleBufferDataIsReady($0 as! CMSampleBuffer) }
                builder.getSize { CMSampleBufferGetTotalSampleSize($0 as! CMSampleBuffer) }
                builder.dataBecameReadyNotification = kCMSampleBufferNotification_DataBecameReady as String
                guard sorted else { return }
                builder.compare { first, second in
                    let order = CMTimeCompare(
                        presentationTime(first as! CMSampleBuffer), presentationTime(second as! CMSampleBuffer))
                    return order < 0 ? .compareLessThan : order > 0 ? .compareGreaterThan : .compareEqualTo
                }
            }
        }

        public static let unsortedSampleBuffers =
            samples({ CMSampleBufferGetPresentationTimeStamp($0) }, sorted: false)

        public static let outputPTSSortedSampleBuffers =
            samples({ CMSampleBufferGetOutputPresentationTimeStamp($0) }, sorted: true)
    }
}

private typealias TimeBlock = @convention(block) (CMBuffer) -> CMTime
private typealias FlagBlock = @convention(block) (CMBuffer) -> Bool
private typealias OrderBlock = @convention(block) (CMBuffer, CMBuffer) -> CFComparisonResult
private typealias SizeBlock = @convention(block) (CMBuffer) -> Int

// Laid out like the C record of blocks, which is read only while the queue is made.
private struct BlockRecord {
    var version: UInt32
    var decodeTime: TimeBlock?
    var presentationTime: TimeBlock?
    var length: TimeBlock
    var ready: FlagBlock?
    var order: OrderBlock?
    var readyNotification: Unmanaged<CFString>?
    var size: SizeBlock?
}

private typealias QueueMaker = @convention(c) (
    CFAllocator?, CMItemCount, UnsafeRawPointer, UnsafeMutablePointer<Unmanaged<CMBufferQueue>?>
) -> OSStatus

private func timeBlock(_ handler: CMBufferGetTimeHandler?) -> TimeBlock? {
    handler.map { handler in { handler($0) } }
}

public protocol _CMBufferQueueInitTrampoline: _CMInitTrampoline where T == CMBufferQueue {}

extension CMBufferQueue: _CMBufferQueueInitTrampoline {
    public typealias T = CMBufferQueue
}

extension _CMBufferQueueInitTrampoline {
    public init(capacity: CMItemCount, handlers: CMBufferQueue.Handlers) throws {
        let name = "CMBufferQueueCreateWithHandlers"
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else {
            throw CMBufferQueue.Error.allocationFailed
        }
        let make = unsafeBitCast(symbol, to: QueueMaker.self)
        let notification = handlers.dataBecameReadyNotification.map { $0 as CFString }
        let record = BlockRecord(
            version: handlers.getSize == nil ? 0 : 1, decodeTime: timeBlock(handlers.getDecodeTimeStamp),
            presentationTime: timeBlock(handlers.getPresentationTimeStamp),
            length: timeBlock(handlers.getDuration)!,
            ready: handlers.isDataReady.map { handler in { handler($0) } },
            order: handlers.compare.map { handler in { handler($0, $1) } },
            readyNotification: notification.map { Unmanaged.passUnretained($0) },
            size: handlers.getSize.map { handler in { handler($0) } })
        var made: Unmanaged<CMBufferQueue>?
        let status = withExtendedLifetime(notification) {
            withUnsafeBytes(of: record) { make(kCFAllocatorDefault, capacity, $0.baseAddress!, &made) }
        }
        try checkMediaStatus(status)
        guard let queue = made?.takeRetainedValue() else { throw CMBufferQueue.Error.allocationFailed }
        self.init(referencing: queue)
    }
}

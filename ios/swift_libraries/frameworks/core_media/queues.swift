// The first-in, first-out queues CoreMedia gives for samples.
//
// Used by games that pass samples between their decoder and their player.
// Uses CoreMedia's simple queue and buffer queue calls.
//
// Main parts, in order: errors, the simple queue, the buffer queue and its triggers.

import Foundation
@_exported import CoreMedia

extension CMSimpleQueue {
    public struct Error: Sendable {
        public static let allocationFailed = mediaError(-12770)
        public static let requiredParameterMissing = mediaError(-12771)
        public static let parameterOutOfRange = mediaError(-12772)
        public static let queueIsFull = mediaError(-12773)
    }
}

public protocol _CMSimpleQueueInitTrampoline: _CMInitTrampoline where T == CMSimpleQueue {}

extension CMSimpleQueue: _CMSimpleQueueInitTrampoline {
    public typealias T = CMSimpleQueue
}

extension _CMSimpleQueueInitTrampoline {
    public init(capacity: Int) throws {
        var result: CMSimpleQueue?
        try checkMediaStatus(CMSimpleQueueCreate(
            allocator: kCFAllocatorDefault, capacity: Int32(capacity), queueOut: &result))
        self.init(referencing: result!)
    }
}

extension CMSimpleQueue {
    public static var typeID: CFTypeID { CMSimpleQueueGetTypeID() }

    public func enqueue(_ element: UnsafeRawPointer) throws {
        try checkMediaStatus(CMSimpleQueueEnqueue(self, element: element))
    }

    public func dequeue() -> UnsafeRawPointer? { CMSimpleQueueDequeue(self) }

    public var head: UnsafeRawPointer? { CMSimpleQueueGetHead(self) }

    public func reset() throws {
        try checkMediaStatus(CMSimpleQueueReset(self))
    }

    public var capacity: Int { Int(CMSimpleQueueGetCapacity(self)) }

    public var count: Int { Int(CMSimpleQueueGetCount(self)) }

    public var fullness: Float { capacity == 0 ? 0 : Float(count) / Float(capacity) }
}

extension CMBufferQueue {
    public struct Error: Sendable {
        public static let allocationFailed = mediaError(-12760)
        public static let requiredParameterMissing = mediaError(-12761)
        public static let invalidCMBufferCallbacksStruct = mediaError(-12762)
        public static let enqueueAfterEndOfData = mediaError(-12763)
        public static let queueIsFull = mediaError(-12764)
        public static let badTriggerDuration = mediaError(-12765)
        public static let cannotModifyQueueFromTriggerCallback = mediaError(-12766)
        public static let invalidTriggerCondition = mediaError(-12767)
        public static let invalidTriggerToken = mediaError(-12768)
        public static let invalidBuffer = mediaError(-12769)
    }

    public typealias TriggerToken = CMBufferQueueTriggerToken

    public static var typeID: CFTypeID { CMBufferQueueGetTypeID() }

    public func enqueue(_ buffer: CMBuffer) throws {
        try checkMediaStatus(CMBufferQueueEnqueue(self, buffer: buffer))
    }

    public func dequeue() -> CMBuffer? { CMBufferQueueDequeue(self) }

    public func dequeueIfDataReady() -> CMBuffer? { CMBufferQueueDequeueIfDataReady(self) }

    public var head: CMBuffer? { CMBufferQueueGetHead(self) }

    public var isEmpty: Bool { CMBufferQueueIsEmpty(self) }

    public func markEndOfData() throws {
        try checkMediaStatus(CMBufferQueueMarkEndOfData(self))
    }

    public var containsEndOfData: Bool { CMBufferQueueContainsEndOfData(self) }

    public var isAtEndOfData: Bool { CMBufferQueueIsAtEndOfData(self) }

    public func reset() throws {
        try checkMediaStatus(CMBufferQueueReset(self))
    }

    public func reset(_ body: (CMBuffer) throws -> Void) throws {
        while let buffer = dequeue() { try body(buffer) }
        try reset()
    }

    public var bufferCount: CMItemCount { CMBufferQueueGetBufferCount(self) }

    public var duration: CMTime { CMBufferQueueGetDuration(self) }

    public var minDecodeTimeStamp: CMTime { CMBufferQueueGetMinDecodeTimeStamp(self) }

    public var firstDecodeTimeStamp: CMTime { CMBufferQueueGetFirstDecodeTimeStamp(self) }

    public var minPresentationTimeStamp: CMTime { CMBufferQueueGetMinPresentationTimeStamp(self) }

    public var firstPresentationTimeStamp: CMTime { CMBufferQueueGetFirstPresentationTimeStamp(self) }

    public var maxPresentationTimeStamp: CMTime { CMBufferQueueGetMaxPresentationTimeStamp(self) }

    public var endPresentationTimeStamp: CMTime { CMBufferQueueGetEndPresentationTimeStamp(self) }

    public var totalSize: Int { CMBufferQueueGetTotalSize(self) }

    public enum TriggerCondition: Sendable {
        case whenDurationBecomesLessThan(CMTime)
        case whenDurationBecomesLessThanOrEqualTo(CMTime)
        case whenDurationBecomesGreaterThan(CMTime)
        case whenDurationBecomesGreaterThanOrEqualTo(CMTime)
        case whenMinPresentationTimeStampChanges
        case whenMaxPresentationTimeStampChanges
        case whenDataBecomesReady
        case whenEndOfDataReached
        case whenReset
        case whenBufferCountBecomesLessThan(CMItemCount)
        case whenBufferCountBecomesGreaterThan(CMItemCount)
    }

    public func installTrigger(
        condition: TriggerCondition, _ body: CMBufferQueueTriggerHandler? = nil
    ) throws -> TriggerToken {
        var token: CMBufferQueueTriggerToken?
        let kind: CMBufferQueueTriggerCondition
        var time = CMTime.zero
        var count = 0
        var counted = false
        switch condition {
        case .whenDurationBecomesLessThan(let limit): (kind, time) = (1, limit)
        case .whenDurationBecomesLessThanOrEqualTo(let limit): (kind, time) = (2, limit)
        case .whenDurationBecomesGreaterThan(let limit): (kind, time) = (3, limit)
        case .whenDurationBecomesGreaterThanOrEqualTo(let limit): (kind, time) = (4, limit)
        case .whenMinPresentationTimeStampChanges: kind = 5
        case .whenMaxPresentationTimeStampChanges: kind = 6
        case .whenDataBecomesReady: kind = 7
        case .whenEndOfDataReached: kind = 8
        case .whenReset: kind = 9
        case .whenBufferCountBecomesLessThan(let limit): (kind, count, counted) = (10, limit, true)
        case .whenBufferCountBecomesGreaterThan(let limit): (kind, count, counted) = (11, limit, true)
        }
        if counted {
            try checkMediaStatus(CMBufferQueueInstallTriggerHandlerWithIntegerThreshold(
                self, kind, count, &token, body))
        } else {
            try checkMediaStatus(CMBufferQueueInstallTriggerHandler(
                self, kind, time, &token, body))
        }
        return token!
    }

    public func removeTrigger(_ triggerToken: TriggerToken) throws {
        try checkMediaStatus(CMBufferQueueRemoveTrigger(self, triggerToken: triggerToken))
    }

    public func testTrigger(_ triggerToken: TriggerToken) -> Bool {
        CMBufferQueueTestTrigger(self, triggerToken: triggerToken)
    }

    public struct Buffers: Sequence {
        public typealias Element = AnyObject

        let queue: CMBufferQueue

        public struct Iterator: IteratorProtocol {
            var rest: IndexingIterator<[CMBuffer]>

            public mutating func next() -> CMBuffer? { rest.next() }
        }

        public func makeIterator() -> Iterator {
            var found: [CMBuffer] = []
            _ = CMBufferQueueCallForEachBuffer(queue, callback: { buffer, context in
                context!.assumingMemoryBound(to: [CMBuffer].self).pointee.append(buffer)
                return 0
            }, refcon: &found)
            return Iterator(rest: found.makeIterator())
        }
    }

    public var buffers: Buffers { Buffers(queue: self) }

    public func setValidationHandler(_ body: @escaping (CMBufferQueue, CMBuffer) throws -> Void) {
        _ = CMBufferQueueSetValidationHandler(self) { queue, buffer in
            do {
                try body(queue, buffer)
                return 0
            } catch {
                return OSStatus((error as NSError).code)
            }
        }
    }
}

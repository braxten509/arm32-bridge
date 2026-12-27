// Gives the streams of playback measurements and the variants' bit rates.
//
// Used by games that watch how well video streaming goes.
// Uses no measurement source: players here record none, so the streams end at once.
//
// Main parts, in order: one kind's stream, merged streams, event time ranges, and variant values.

@_exported import AVFoundation
import Foundation

extension AVMetricEventStreamPublisher {
    public func metrics<MetricEvent>(forType metricType: MetricEvent.Type) -> AVMetrics<MetricEvent>
    where MetricEvent: AVMetricEvent {
        AVMetrics<MetricEvent>()
    }

    public func allMetrics() -> AVMetrics<AVMetricEvent> {
        AVMetrics<AVMetricEvent>()
    }
}

public struct AVMetrics<MetricEvent>: AsyncSequence, @unchecked Sendable where MetricEvent: AVMetricEvent {
    public func makeAsyncIterator() -> AVMetrics<MetricEvent>.AsyncIterator { AsyncIterator() }

    public typealias Element = MetricEvent

    public struct AsyncIterator: AsyncIteratorProtocol {
        public mutating func next() async throws -> MetricEvent? { nil }

        public typealias Element = MetricEvent
        public typealias Failure = any Error
    }

    public func chronologicalMerge<OtherSecondMetric, each MetricEventPack>(
        with secondMetric: AVMetrics<OtherSecondMetric>, _ metrics: repeat AVMetrics<each MetricEventPack>
    ) -> AVMergedMetrics<MetricEvent, OtherSecondMetric, repeat each MetricEventPack>
    where OtherSecondMetric: AVMetricEvent, repeat each MetricEventPack: AVMetricEvent {
        AVMergedMetrics<MetricEvent, OtherSecondMetric, repeat each MetricEventPack>()
    }

    public typealias Failure = any Error
}

public struct AVMergedMetrics<MetricEvent1, MetricEvent2, each MetricEventPack>: AsyncSequence
where MetricEvent1: AVMetricEvent, MetricEvent2: AVMetricEvent, repeat each MetricEventPack: AVMetricEvent {
    public func makeAsyncIterator()
        -> AVMergedMetrics<MetricEvent1, MetricEvent2, repeat each MetricEventPack>.AsyncIterator
    {
        AsyncIterator()
    }

    public typealias Element = (AVMetricEvent, any AVMetricEventStreamPublisher)

    public struct AsyncIterator: AsyncIteratorProtocol {
        public mutating func next() async throws -> (AVMetricEvent, any AVMetricEventStreamPublisher)? { nil }

        public typealias Element = (AVMetricEvent, any AVMetricEventStreamPublisher)
        public typealias Failure = any Error
    }

    public typealias Failure = any Error
}

@objc private protocol LoadedRanges: NSObjectProtocol {
    var loadedTimeRanges: [NSValue] { get }
    var peakBitRate: Double { get }
    var averageBitRate: Double { get }
    var nominalFrameRate: Double { get }
    var codecTypes: [NSNumber] { get }
    var formatIDs: [NSNumber] { get }
    var channelCount: Int { get }
}

private func metricValues(_ object: AnyObject) -> any LoadedRanges {
    unsafeBitCast(object, to: (any LoadedRanges).self)
}

private func ranges(of object: AnyObject) -> [CMTimeRange] {
    metricValues(object).loadedTimeRanges.map { $0.timeRangeValue }
}

private func positive(_ value: Double) -> Double? { value > 0 ? value : nil }

extension AVMetricPlayerItemLikelyToKeepUpEvent {
    @nonobjc public var loadedTimeRanges: [CMTimeRange] { ranges(of: self) }
}

extension AVMetricPlayerItemVariantSwitchEvent {
    @nonobjc public var loadedTimeRanges: [CMTimeRange] { ranges(of: self) }
}

extension AVMetricPlayerItemVariantSwitchStartEvent {
    @nonobjc public var loadedTimeRanges: [CMTimeRange] { ranges(of: self) }
}

extension AVPlayerItemSegment {
    @nonobjc public var loadedTimeRanges: [CMTimeRange] { ranges(of: self) }
}

extension AVAssetVariant {
    @nonobjc public var peakBitRate: Double? { positive(metricValues(self).peakBitRate) }
    @nonobjc public var averageBitRate: Double? { positive(metricValues(self).averageBitRate) }
}

extension AVAssetVariant.VideoAttributes {
    @nonobjc public var nominalFrameRate: Double? { positive(metricValues(self).nominalFrameRate) }
    @nonobjc public var codecTypes: [CMVideoCodecType] { metricValues(self).codecTypes.map { $0.uint32Value } }
}

extension AVAssetVariant.AudioAttributes {
    @nonobjc public var formatIDs: [AudioFormatID] { metricValues(self).formatIDs.map { $0.uint32Value } }
}

extension AVAssetVariant.AudioAttributes.RenditionSpecificAttributes {
    @nonobjc public var channelCount: Int? {
        let count = metricValues(self).channelCount
        return count > 0 ? count : nil
    }
}

extension AVAsynchronousVideoCompositionRequest {
    @nonobjc public var sourceSampleDataTrackIDs: [CMPersistentTrackID] {
        let numbers = (self as NSObject).value(forKey: "sourceSampleDataTrackIDs") as? [NSNumber] ?? []
        return numbers.map { $0.int32Value }
    }
}

extension AVSampleBufferVideoRenderer {
    public enum PresentationTimeExpectation: Sendable {
        case none
        case monotonicallyIncreasing
        case minimumUpcoming(CMTime)
    }

    public var presentationTimeExpectation: AVSampleBufferVideoRenderer.PresentationTimeExpectation {
        @available(*, unavailable)
        get { .none }
        set {
            // A hint for saving power; drawing here needs none.
        }
    }
}

extension AVAssetReader {
    public func start() throws {
        guard startReading() else {
            throw error ?? NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue)
        }
    }
}

extension AVAssetWriter {
    public func start() throws {
        guard startWriting() else {
            throw error ?? NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue)
        }
    }
}

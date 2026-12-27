// Player items, interstitial events, players' audio connection and the players' notification messages.
//
// Used by games that play videos.
// Uses the player, player item and interstitial event classes.
//
// Main parts, in order: player items, players, interstitial events, and the schedule message.

@_exported import AVFoundation
import Foundation

extension AVPlayerItem {
    @MainActor @preconcurrency
    public convenience init(asset: AVAsset, automaticallyLoadedAssetKeys: [AVPartialAsyncProperty<AVAsset>] = []) {
        self.init(asset: asset, automaticallyLoadedAssetKeys: automaticallyLoadedAssetKeys.map { $0.key })
    }

    @_alwaysEmitIntoClient public nonisolated convenience init(asset: any AVAsset & Sendable) {
        self.init(asset: asset as AVAsset)
    }

    @_alwaysEmitIntoClient public nonisolated convenience init(
        asset: any AVAsset & Sendable, automaticallyLoadedAssetKeys: [AVPartialAsyncProperty<AVAsset>]
    ) {
        self.init(asset: asset as AVAsset, automaticallyLoadedAssetKeys: automaticallyLoadedAssetKeys)
    }

    public nonisolated func seek(to date: Date) async -> Bool {
        await withCheckedContinuation { (continuation: CheckedContinuation<Bool, Never>) in
            let started = seek(to: date) { finished in continuation.resume(returning: finished) }
            if !started { continuation.resume(returning: false) }
        }
    }
}

extension AVPlayer {
    public nonisolated func setDisconnectedFromSystemAudio(
        _ disconnected: Bool, completionHandler: (@Sendable () -> Void)? = nil
    ) {
        // A phone has one audio system to be connected to, so there is nothing to switch.
        completionHandler?()
    }
}

extension AVURLAsset {
    @_alwaysEmitIntoClient public convenience init(url: URL) {
        self.init(url: url, options: nil)
    }
}

extension AVMovie {
    @_alwaysEmitIntoClient public convenience init(url: URL) {
        self.init(url: url, options: nil)
    }
}

extension AVAsset {
    public func loadChapterMetadataGroups(
        withTitleLocale locale: Locale, containingItemsWithCommonKeys commonKeys: [AVMetadataKey] = []
    ) async throws -> [AVTimedMetadataGroup] {
        _ = try await load(.availableChapterLocales)
        return chapterMetadataGroups(withTitleLocale: locale, containingItemsWithCommonKeys: commonKeys)
    }
}

extension AVPlayerInterstitialEvent {
    public convenience init(
        primaryItem: AVPlayerItem, identifier: String?, time: CMTime, templateItems: [AVPlayerItem],
        restrictions: AVPlayerInterstitialEvent.Restrictions = [], resumptionOffset: CMTime = .indefinite,
        playoutLimit: CMTime = .invalid, userDefinedAttributes: [String: Any] = [:]
    ) {
        self.init(__primaryItem: primaryItem, identifier: identifier, time: time, templateItems: templateItems,
            restrictions: restrictions, resumptionOffset: resumptionOffset, playoutLimit: playoutLimit,
            userDefinedAttributes: userDefinedAttributes)
    }

    public convenience init(
        primaryItem: AVPlayerItem, identifier: String?, date: Date, templateItems: [AVPlayerItem],
        restrictions: AVPlayerInterstitialEvent.Restrictions = [], resumptionOffset: CMTime = .indefinite,
        playoutLimit: CMTime = .invalid, userDefinedAttributes: [String: Any] = [:]
    ) {
        self.init(__primaryItem: primaryItem, identifier: identifier, date: date, templateItems: templateItems,
            restrictions: restrictions, resumptionOffset: resumptionOffset, playoutLimit: playoutLimit,
            userDefinedAttributes: userDefinedAttributes)
    }
}

private let scheduleIdentifierKey = "AVPlayerInterstitialEventMonitorScheduleRequestIdentifierKey"
private let scheduleDataKey = "AVPlayerInterstitialEventMonitorScheduleRequestResponseKey"
private let scheduleErrorKey = "AVPlayerInterstitialEventMonitorScheduleRequestErrorKey"

extension AVPlayerInterstitialEventMonitor {
    public struct ScheduleRequestCompleted: NotificationCenter.AsyncMessage {
        public static var name: Notification.Name {
            Notification.Name("AVPlayerInterstitialEventMonitorScheduleRequestCompleted")
        }

        public typealias Subject = AVPlayerInterstitialEventMonitor

        public let scheduleIdentifier: String
        public let result: Result<Data, any Error>

        public static func makeMessage(
            _ notification: Notification
        ) -> AVPlayerInterstitialEventMonitor.ScheduleRequestCompleted? {
            guard let identifier = notification.userInfo?[scheduleIdentifierKey] as? String else { return nil }
            if let error = notification.userInfo?[scheduleErrorKey] as? any Error {
                return ScheduleRequestCompleted(scheduleIdentifier: identifier, result: .failure(error))
            }
            let data = notification.userInfo?[scheduleDataKey] as? Data ?? Data()
            return ScheduleRequestCompleted(scheduleIdentifier: identifier, result: .success(data))
        }

        public static func makeNotification(
            _ message: AVPlayerInterstitialEventMonitor.ScheduleRequestCompleted
        ) -> Notification {
            var information: [String: Any] = [scheduleIdentifierKey: message.scheduleIdentifier]
            switch message.result {
            case .success(let data): information[scheduleDataKey] = data
            case .failure(let error): information[scheduleErrorKey] = error
            }
            return Notification(name: name, userInfo: information)
        }
    }
}

extension AVPlayerItemIntegratedTimelineSnapshot {
    public func segmentAndOffsetIntoSegment(forTimelineTime: CMTime) -> (AVPlayerItemSegment, CMTime) {
        var offset = CMTime.zero
        for segment in segments {
            let range = segment.timeMapping.target
            if forTimelineTime < range.end {
                offset = max(CMTime.zero, forTimelineTime - range.start)
                return (segment, offset)
            }
        }
        let last = segments[segments.count - 1]
        return (last, last.timeMapping.target.duration)
    }
}

extension AVPlayerItemIntegratedTimeline {
    public struct PeriodicTimes: AsyncSequence, Sendable {
        public typealias Element = CMTime

        fileprivate let timeline: AVPlayerItemIntegratedTimeline
        fileprivate let interval: CMTime

        public func makeAsyncIterator() -> AVPlayerItemIntegratedTimeline.PeriodicTimes.Iterator {
            let (stream, continuation) = AsyncStream<CMTime>.makeStream()
            let timeline = timeline
            let observer = ObserverBox(
                timeline.__addPeriodicTimeObserver(forInterval: interval, queue: nil) { continuation.yield($0) })
            continuation.onTermination = { _ in timeline.__removeTimeObserver(observer.value) }
            return Iterator(base: stream.makeAsyncIterator())
        }

        public struct Iterator: AsyncIteratorProtocol {
            fileprivate var base: AsyncStream<CMTime>.Iterator

            public mutating func next() async -> AVPlayerItemIntegratedTimeline.PeriodicTimes.Element? {
                await base.next()
            }

            public typealias Element = AVPlayerItemIntegratedTimeline.PeriodicTimes.Element
            public typealias Failure = Never
        }

        public typealias AsyncIterator = AVPlayerItemIntegratedTimeline.PeriodicTimes.Iterator
        public typealias Failure = Never
    }

    public struct BoundaryTimes: AsyncSequence, Sendable {
        public typealias Element = CMTime

        fileprivate let timeline: AVPlayerItemIntegratedTimeline
        fileprivate let segment: AVPlayerItemSegment
        fileprivate let offsets: [CMTime]

        public func makeAsyncIterator() -> AVPlayerItemIntegratedTimeline.BoundaryTimes.Iterator {
            let (stream, continuation) = AsyncStream<CMTime>.makeStream()
            let timeline = timeline
            let observer = ObserverBox(
                timeline.__addBoundaryTimeObserver(
                    for: segment, offsetsIntoSegment: offsets.map { NSValue(time: $0) }, queue: nil
                ) { _ in continuation.yield(timeline.currentSnapshot.currentTime) })
            continuation.onTermination = { _ in timeline.__removeTimeObserver(observer.value) }
            return Iterator(base: stream.makeAsyncIterator())
        }

        public struct Iterator: AsyncIteratorProtocol {
            fileprivate var base: AsyncStream<CMTime>.Iterator

            public mutating func next() async -> AVPlayerItemIntegratedTimeline.BoundaryTimes.Element? {
                await base.next()
            }

            public typealias Element = AVPlayerItemIntegratedTimeline.BoundaryTimes.Element
            public typealias Failure = Never
        }

        public typealias AsyncIterator = AVPlayerItemIntegratedTimeline.BoundaryTimes.Iterator
        public typealias Failure = Never
    }

    public func periodicTimes(forInterval: CMTime) -> AVPlayerItemIntegratedTimeline.PeriodicTimes {
        PeriodicTimes(timeline: self, interval: forInterval)
    }

    public func boundaryTimes(
        for segment: AVPlayerItemSegment, offsetsIntoSegment: [CMTime]
    ) -> AVPlayerItemIntegratedTimeline.BoundaryTimes {
        BoundaryTimes(timeline: self, segment: segment, offsets: offsetsIntoSegment)
    }
}

/// Carries a time observer's token into the stream's closing block.
private struct ObserverBox<Value>: @unchecked Sendable {
    let value: Value
    init(_ value: Value) { self.value = value }
}

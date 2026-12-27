// Feeding samples to the video and sound renderers with async calls, and hearing what goes wrong.
//
// Used by games that decode their own video or sound and play it in step.
// Uses the renderers, their notifications and the render synchronizer.
//
// Main parts, in order: the shared feed, the video receiver, the sound receiver, the synchronizer's calls.

import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
@_exported import AVFoundation

/// Waiting for one renderer to want more, shared by both receivers. A flush lets every waiter go.
private final class RendererFeed: @unchecked Sendable {
    let renderer: any AVQueuedSampleBufferRendering
    private let lock = NSLock()
    private let queue = DispatchQueue(label: "renderer feed")
    private var flushes = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var watching = false

    init(_ renderer: any AVQueuedSampleBufferRendering) { self.renderer = renderer }

    var flushCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return flushes
    }

    private func release(flushed: Bool) {
        lock.lock()
        if flushed { flushes += 1 }
        let released = waiting
        waiting = []
        watching = false
        lock.unlock()
        renderer.stopRequestingMediaData()
        released.forEach { $0.resume() }
    }

    func flushed() { release(flushed: true) }

    nonisolated(nonsending) func untilWanted() async {
        if renderer.isReadyForMoreMediaData { return }
        await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                lock.lock()
                waiting.append(continuation)
                let start = !watching
                watching = true
                lock.unlock()
                if start {
                    renderer.requestMediaDataWhenReady(on: queue) { [weak self] in self?.release(flushed: false) }
                }
            }
        } onCancel: {
            release(flushed: false)
        }
    }

    func enqueue(_ sample: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        sample.withUnsafeSampleBuffer { renderer.enqueue($0) }
    }
}

/// The error a renderer reports, or a plain one when it gives none.
private func rendererError(_ error: (any Error)?) -> any Error { error ?? AVError(.unknown) }

/// Turns notifications of one object into a stream that ends when nobody reads it any more.
private func events<Event: Sendable>(
    of object: AnyObject, _ names: [String: @Sendable (Notification) -> Event]
) -> AsyncStream<Event> {
    AsyncStream { stream in
        let tokens = names.map { name, make in
            NotificationCenter.default.addObserver(
                forName: Notification.Name(name), object: object, queue: nil
            ) { note in
                stream.yield(make(note))
            }
        }
        nonisolated(unsafe) let held = tokens
        stream.onTermination = { _ in held.forEach { NotificationCenter.default.removeObserver($0) } }
    }
}

private let decodeFailure = "AVSampleBufferVideoRendererDidFailToDecodeNotification"
private let decodeFailureKey = "AVSampleBufferVideoRendererDidFailToDecodeNotificationErrorKey"
private let flushNeeded = "AVSampleBufferVideoRendererRequiresFlushToResumeDecodingDidChangeNotification"
private let flushedAlone = "AVSampleBufferAudioRendererWasFlushedAutomaticallyNotification"
private let flushTimeKey = "AVSampleBufferAudioRendererFlushTimeKey"
private let outputChanged = "AVSampleBufferAudioRendererOutputConfigurationDidChangeNotification"

extension AVSampleBufferVideoRenderer {
    public class Receiver {
        let video: AVSampleBufferVideoRenderer
        private let feed: RendererFeed

        init(_ video: AVSampleBufferVideoRenderer) {
            self.video = video
            feed = RendererFeed(video)
        }

        public enum EnqueueResult: Sendable {
            case enqueued
            case enqueuedWithDecodeFailures([any Error])
            case cancelledDueToFlush
            case cancelledDueToFlushRequiredToResume(any Error)
            case cancelledDueToError(any Error)
        }

        private var blocked: EnqueueResult? {
            if video.status == .failed { return .cancelledDueToError(rendererError(video.error)) }
            if video.requiresFlushToResumeDecoding {
                return .cancelledDueToFlushRequiredToResume(rendererError(video.error))
            }
            return nil
        }

        public nonisolated(nonsending) func enqueue(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) async throws -> EnqueueResult {
            let before = feed.flushCount
            await feed.untilWanted()
            try Task.checkCancellation()
            if feed.flushCount != before { return .cancelledDueToFlush }
            return enqueueImmediately(sampleBuffer)
        }

        public func enqueueImmediately(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) -> EnqueueResult {
            if let blocked = blocked { return blocked }
            feed.enqueue(sampleBuffer)
            return blocked ?? .enqueued
        }

        public func flush() {
            video.flush()
            feed.flushed()
        }

        public nonisolated(nonsending) func flush(removingDisplayedImage removeDisplayedImage: Bool) async {
            feed.flushed()
            let video = video
            await withCheckedContinuation { continuation in
                video.flush(removingDisplayedImage: removeDisplayedImage) { continuation.resume() }
            }
        }

        public enum RenderingEvent: Sendable {
            case didFailToDecode([any Error])
            case requiresFlushToResumeDecoding(any Error)
            case failed(any Error)
        }

        public var renderingEventsAfterFinishedEnqueuing: some Sendable & AsyncSequence<RenderingEvent, Never> {
            events(
                of: video,
                [
                    decodeFailure: { note in
                        .didFailToDecode([rendererError(note.userInfo?[decodeFailureKey] as? any Error)])
                    },
                    flushNeeded: { note in
                        let video = note.object as? AVSampleBufferVideoRenderer
                        return .requiresFlushToResumeDecoding(rendererError(video?.error))
                    },
                ])
        }
    }

    public var recommendedPixelBufferAttributes: CVPixelBufferAttributes {
        let name = NSSelectorFromString("recommendedPixelBufferAttributes")
        if responds(to: name), let found = perform(name)?.takeUnretainedValue() as? [String: Any] {
            return CVPixelBufferAttributes(found)
        }
        return CVPixelBufferAttributes(
            pixelFormatTypes: [kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelFormatType_32BGRA],
            isMetalCompatible: true)
    }
}

extension AVSampleBufferAudioRenderer {
    public class Receiver {
        let audio: AVSampleBufferAudioRenderer
        private let feed: RendererFeed

        init(_ audio: AVSampleBufferAudioRenderer) {
            self.audio = audio
            feed = RendererFeed(audio)
        }

        public enum SuggestedFlushReason: Sendable {
            case wasFlushedAutomatically(at: CMTime)
            case outputConfigurationChanged
        }

        public enum EnqueueResult: Sendable {
            case enqueued
            case enqueuedWithSuggestedFlush([SuggestedFlushReason])
            case cancelledDueToFlush
            case cancelledDueToError(any Error)
        }

        public nonisolated(nonsending) func enqueue(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) async throws -> EnqueueResult {
            let before = feed.flushCount
            await feed.untilWanted()
            try Task.checkCancellation()
            if feed.flushCount != before { return .cancelledDueToFlush }
            return enqueueImmediately(sampleBuffer)
        }

        public func enqueueImmediately(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) -> EnqueueResult {
            if audio.status == .failed { return .cancelledDueToError(rendererError(audio.error)) }
            feed.enqueue(sampleBuffer)
            if audio.status == .failed { return .cancelledDueToError(rendererError(audio.error)) }
            return .enqueued
        }

        public func flush() {
            audio.flush()
            feed.flushed()
        }

        public nonisolated(nonsending) func flush(fromSourceTime sourceTime: CMTime) async -> Bool {
            feed.flushed()
            let audio = audio
            return await withCheckedContinuation { continuation in
                audio.flush(fromSourceTime: sourceTime) { continuation.resume(returning: $0) }
            }
        }

        public enum RenderingEvent: Sendable {
            case wasFlushedAutomatically(at: CMTime)
            case outputConfigurationChanged
            case failed(any Error)
        }

        public var renderingEventsAfterFinishedEnqueuing: some Sendable & AsyncSequence<RenderingEvent, Never> {
            events(
                of: audio,
                [
                    flushedAlone: { note in
                        let time = (note.userInfo?[flushTimeKey] as? NSValue)?.timeValue ?? .invalid
                        return .wasFlushedAutomatically(at: time)
                    },
                    outputChanged: { _ in .outputConfigurationChanged },
                ])
        }
    }
}

extension AVSampleBufferRenderSynchronizer {
    public func sampleBufferReceiver(
        adding renderer: AVSampleBufferVideoRenderer
    ) -> sending AVSampleBufferVideoRenderer.Receiver {
        addRenderer(renderer)
        return AVSampleBufferVideoRenderer.Receiver(renderer)
    }

    public func sampleBufferReceiver(
        adding renderer: AVSampleBufferAudioRenderer
    ) -> sending AVSampleBufferAudioRenderer.Receiver {
        addRenderer(renderer)
        return AVSampleBufferAudioRenderer.Receiver(renderer)
    }

    private func removing(_ renderer: any AVQueuedSampleBufferRendering, at time: CMTime) async -> Bool {
        await withCheckedContinuation { continuation in
            removeRenderer(renderer, at: time) { continuation.resume(returning: $0) }
        }
    }

    public func removeReceiver(
        _ receiver: sending AVSampleBufferVideoRenderer.Receiver, at time: CMTime
    ) async -> Bool {
        await removing(receiver.video, at: time)
    }

    public func removeReceiver(
        _ receiver: sending AVSampleBufferAudioRenderer.Receiver, at time: CMTime
    ) async -> Bool {
        await removing(receiver.audio, at: time)
    }
}

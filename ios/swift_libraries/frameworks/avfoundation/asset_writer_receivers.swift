// Giving an asset writer its samples with async calls that wait until the writer wants more.
//
// Used by games that record their own video, sound, captions or timed notes.
// Uses the writer's inputs and adaptors, and watches them for readiness.
//
// Main parts, in order: waiting for readiness, the passes of a multi-pass write, one receiver per kind,
// the writer's makers.

import AVFoundation
import CoreMedia
import CoreVideo
import Foundation
@_exported import AVFoundation

private final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: CheckedContinuation<Void, Never>?
    private var done = false

    func wait(on continuation: CheckedContinuation<Void, Never>) {
        lock.lock()
        let finished = done
        if !finished { waiting = continuation }
        lock.unlock()
        if finished { continuation.resume() }
    }

    func finish() {
        lock.lock()
        done = true
        let continuation = waiting
        waiting = nil
        lock.unlock()
        continuation?.resume()
    }
}

/// One input of one writer: the part all receivers share.
final class WriterFeed {
    let writer: AVAssetWriter
    let input: AVAssetWriterInput
    let multiPass: Bool

    init(_ writer: AVAssetWriter, _ input: AVAssetWriterInput, multiPass: Bool) {
        self.writer = writer
        self.input = input
        self.multiPass = multiPass
        if multiPass { input.performsMultiPassEncodingIfSupported = true }
        if !writer.inputs.contains(input) { writer.add(input) }
    }

    private var failure: Error { writer.error ?? AVError(.unknown) }

    private nonisolated(nonsending) func untilReady() async throws {
        while !input.isReadyForMoreMediaData {
            try Task.checkCancellation()
            guard writer.status == .writing else { throw failure }
            let once = Once()
            let watched = [
                input.observe(\.isReadyForMoreMediaData, options: [.initial]) { input, _ in
                    if input.isReadyForMoreMediaData { once.finish() }
                },
                writer.observe(\.status, options: [.initial]) { writer, _ in
                    if writer.status != .writing { once.finish() }
                },
            ]
            await withTaskCancellationHandler {
                await withCheckedContinuation { once.wait(on: $0) }
            } onCancel: {
                once.finish()
            }
            watched.forEach { $0.invalidate() }
        }
    }

    nonisolated(nonsending) func append(_ add: () -> Bool) async throws {
        try await untilReady()
        guard add() else { throw failure }
    }

    func appendImmediately(_ add: () -> Bool) throws -> Bool {
        guard writer.status == .writing else { throw failure }
        guard input.isReadyForMoreMediaData else { return false }
        guard add() else { throw failure }
        return true
    }

    func finish() {
        if multiPass && input.canPerformMultiplePasses {
            input.markCurrentPassAsFinished()
        } else {
            input.markAsFinished()
        }
    }
}

extension AVAssetWriterInput {
    public class MultiPassController {
        private let input: AVAssetWriterInput

        init(_ input: AVAssetWriterInput) { self.input = input }

        public var passDescriptions: (some AsyncSequence<AVAssetWriterInputPassDescription, Never>)? {
            guard input.canPerformMultiplePasses else { return AsyncStream<AVAssetWriterInputPassDescription>?.none }
            let input = input
            return AsyncStream<AVAssetWriterInputPassDescription> { stream in
                input.respondToEachPassDescription(on: DispatchQueue(label: "writer passes")) {
                    if let pass = input.currentPassDescription {
                        stream.yield(pass)
                    } else {
                        input.markAsFinished()
                        stream.finish()
                    }
                }
            }
        }
    }

    public class MetadataReceiver {
        private let feed: WriterFeed
        private let adaptor: AVAssetWriterInputMetadataAdaptor

        init(_ feed: WriterFeed) {
            self.feed = feed
            adaptor = AVAssetWriterInputMetadataAdaptor(assetWriterInput: feed.input)
        }

        public nonisolated(nonsending) func append(_ timedMetadataGroup: AVTimedMetadataGroup) async throws {
            try await feed.append { adaptor.append(timedMetadataGroup) }
        }

        public func appendImmediately(_ timedMetadataGroup: AVTimedMetadataGroup) throws -> Bool {
            try feed.appendImmediately { adaptor.append(timedMetadataGroup) }
        }

        public func finish() { feed.finish() }
    }

    public class CaptionReceiver {
        private let feed: WriterFeed
        private let adaptor: AVAssetWriterInputCaptionAdaptor

        init(_ feed: WriterFeed) {
            self.feed = feed
            adaptor = AVAssetWriterInputCaptionAdaptor(assetWriterInput: feed.input)
        }

        public nonisolated(nonsending) func append(_ caption: AVCaption) async throws {
            try await feed.append { adaptor.append(caption) }
        }

        public nonisolated(nonsending) func append(_ captionGroup: AVCaptionGroup) async throws {
            try await feed.append { adaptor.append(captionGroup) }
        }

        public func appendImmediately(_ caption: AVCaption) throws -> Bool {
            try feed.appendImmediately { adaptor.append(caption) }
        }

        public func appendImmediately(_ captionGroup: AVCaptionGroup) throws -> Bool {
            try feed.appendImmediately { adaptor.append(captionGroup) }
        }

        public func finish() { feed.finish() }
    }

    public class SampleBufferReceiver {
        private let feed: WriterFeed

        init(_ feed: WriterFeed) { self.feed = feed }

        public nonisolated(nonsending) func append(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) async throws {
            try await feed.append { sampleBuffer.withUnsafeSampleBuffer { feed.input.append($0) } }
        }

        public func appendImmediately(
            _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
        ) throws -> Bool {
            try feed.appendImmediately { sampleBuffer.withUnsafeSampleBuffer { feed.input.append($0) } }
        }

        public func finish() { feed.finish() }
    }

    public class PixelBufferReceiver {
        private let feed: WriterFeed
        private let adaptor: AVAssetWriterInputPixelBufferAdaptor
        public let sourcePixelBufferAttributes: CVPixelBufferCreationAttributes?
        public private(set) lazy var pixelBufferPool: CVMutablePixelBuffer.Pool? = sourcePixelBufferAttributes
            .flatMap { try? CVMutablePixelBuffer.Pool(pixelBufferAttributes: $0) }

        init(_ feed: WriterFeed, _ attributes: CVPixelBufferCreationAttributes?) {
            self.feed = feed
            sourcePixelBufferAttributes = attributes
            adaptor = AVAssetWriterInputPixelBufferAdaptor(
                assetWriterInput: feed.input,
                sourcePixelBufferAttributes: attributes?.attributes.dictionaryRepresentation)
        }

        private func add(_ pixelBuffer: CVReadOnlyPixelBuffer, _ time: CMTime) -> Bool {
            pixelBuffer.withUnsafeBuffer { adaptor.append($0, withPresentationTime: time) }
        }

        public nonisolated(nonsending) func append(
            _ pixelBuffer: CVReadOnlyPixelBuffer, with presentationTime: CMTime
        ) async throws {
            try await feed.append { add(pixelBuffer, presentationTime) }
        }

        public func appendImmediately(
            _ pixelBuffer: CVReadOnlyPixelBuffer, with presentationTime: CMTime
        ) throws -> Bool {
            try feed.appendImmediately { add(pixelBuffer, presentationTime) }
        }

        public func finish() { feed.finish() }
    }

    public class TaggedPixelBufferGroupReceiver {
        private let feed: WriterFeed
        private let adaptor: AVAssetWriterInputTaggedPixelBufferGroupAdaptor
        public let sourcePixelBufferAttributes: CVPixelBufferCreationAttributes?
        public private(set) lazy var pixelBufferPool: CVMutablePixelBuffer.Pool? = sourcePixelBufferAttributes
            .flatMap { try? CVMutablePixelBuffer.Pool(pixelBufferAttributes: $0) }

        init(_ feed: WriterFeed, _ attributes: CVPixelBufferCreationAttributes?) {
            self.feed = feed
            sourcePixelBufferAttributes = attributes
            adaptor = AVAssetWriterInputTaggedPixelBufferGroupAdaptor(
                assetWriterInput: feed.input,
                sourcePixelBufferAttributes: attributes?.attributes.dictionaryRepresentation)
        }

        private func add(_ group: [CMTaggedDynamicBuffer], _ time: CMTime) -> Bool {
            adaptor.appendTaggedBuffers(group.withUnsafeTaggedBuffers { $0 }, withPresentationTime: time)
        }

        public nonisolated(nonsending) func append(
            _ taggedPixelBufferGroup: [CMTaggedDynamicBuffer], with presentationTime: CMTime
        ) async throws {
            try await feed.append { add(taggedPixelBufferGroup, presentationTime) }
        }

        public func appendImmediately(
            _ taggedPixelBufferGroup: [CMTaggedDynamicBuffer], with presentationTime: CMTime
        ) throws -> Bool {
            try feed.appendImmediately { add(taggedPixelBufferGroup, presentationTime) }
        }

        public func finish() { feed.finish() }
    }
}

extension AVAssetWriterInputTaggedPixelBufferGroupAdaptor {
    public func appendTaggedBuffers(_ taggedBuffers: [CMTaggedBuffer], withPresentationTime: CMTime) -> Bool {
        let format = CMFormatDescription(taggedBuffers: taggedBuffers)
        let holder = CMSampleBuffer(
            taggedBuffers: taggedBuffers, presentationTimeStamp: withPresentationTime, duration: .invalid,
            formatDescription: format)
        let selector = NSSelectorFromString("appendTaggedPixelBufferGroup:withPresentationTime:")
        typealias Getter = @convention(c) (CMSampleBuffer) -> Unmanaged<AnyObject>?
        typealias Sender = @convention(c) (AnyObject, Selector, AnyObject, CMTime) -> Bool
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CMSampleBufferGetTaggedBufferGroup"),
            let group = unsafeBitCast(symbol, to: Getter.self)(holder)?.takeUnretainedValue(),
            let method = class_getInstanceMethod(type(of: self), selector)
        else { return false }
        let send = unsafeBitCast(method_getImplementation(method), to: Sender.self)
        return withExtendedLifetime(holder) { send(self, selector, group, withPresentationTime) }
    }
}

// Reading an asset's samples one at a time with async calls.
//
// Used by games that decode their own video, sound, captions or timed notes.
// Uses the asset reader, its outputs and their adaptors.
//
// Main parts, in order: what can be read, going back to read again, the provider, the reader's makers,
// timed notes and movie tracks.

import AVFoundation
import CoreMedia
import Foundation
@_exported import AVFoundation

extension AVAssetReaderOutput {
    public protocol SupportedPayload {}

    public class RandomAccessController {
        private let output: AVAssetReaderOutput

        init(_ output: AVAssetReaderOutput) { self.output = output }

        public func resetForReading(timeRanges: [CMTimeRange]) {
            output.reset(forReadingTimeRanges: timeRanges.map { NSValue(timeRange: $0) })
        }

        public func markConfigurationAsFinal() { output.markConfigurationAsFinal() }
    }

    public class Provider<Payload> where Payload: AVAssetReaderOutput.SupportedPayload {
        private let reader: AVAssetReader
        private let take: () -> Payload?
        let adaptor: AnyObject?

        init(reader: AVAssetReader, adaptor: AnyObject? = nil, take: @escaping () -> Payload?) {
            self.reader = reader
            self.adaptor = adaptor
            self.take = take
        }

        public nonisolated(nonsending) func next() async throws -> Payload? {
            try Task.checkCancellation()
            if let payload = take() { return payload }
            if reader.status == .failed { throw reader.error ?? AVError(.unknown) }
            return nil
        }
    }
}

extension CMReadySampleBuffer: AVAssetReaderOutput.SupportedPayload
where Content == CMSampleBuffer.DynamicContent {}

extension AVTimedMetadataGroup: AVAssetReaderOutput.SupportedPayload {}

extension AVCaptionGroup: AVAssetReaderOutput.SupportedPayload {}

extension AVAssetReader {
    private func adopt(_ output: AVAssetReaderOutput) {
        if !outputs.contains(output) { add(output) }
    }

    private func samples(
        _ output: AVAssetReaderOutput
    ) -> AVAssetReaderOutput.Provider<CMReadySampleBuffer<CMSampleBuffer.DynamicContent>> {
        AVAssetReaderOutput.Provider(reader: self) {
            output.copyNextSampleBuffer().map {
                CMReadySampleBuffer<CMSampleBuffer.DynamicContent>(unsafeBuffer: $0)
            }
        }
    }

    public func outputProvider(
        for output: AVAssetReaderOutput
    ) -> sending AVAssetReaderOutput.Provider<CMReadySampleBuffer<CMSampleBuffer.DynamicContent>> {
        adopt(output)
        return samples(output)
    }

    public func outputProviderWithRandomAccess(
        for output: AVAssetReaderOutput
    ) -> sending (
        AVAssetReaderOutput.Provider<CMReadySampleBuffer<CMSampleBuffer.DynamicContent>>,
        AVAssetReaderOutput.RandomAccessController
    ) {
        output.supportsRandomAccess = true
        adopt(output)
        return (samples(output), AVAssetReaderOutput.RandomAccessController(output))
    }

    private func notes(
        _ output: AVAssetReaderTrackOutput
    ) -> AVAssetReaderOutput.Provider<AVTimedMetadataGroup> {
        let adaptor = AVAssetReaderOutputMetadataAdaptor(assetReaderTrackOutput: output)
        return AVAssetReaderOutput.Provider(reader: self, adaptor: adaptor) { adaptor.nextTimedMetadataGroup() }
    }

    public func outputMetadataProvider(
        for output: AVAssetReaderTrackOutput
    ) -> sending AVAssetReaderOutput.Provider<AVTimedMetadataGroup> {
        adopt(output)
        return notes(output)
    }

    public func outputMetadataProviderWithRandomAccess(
        for output: AVAssetReaderTrackOutput
    ) -> sending (AVAssetReaderOutput.Provider<AVTimedMetadataGroup>, AVAssetReaderOutput.RandomAccessController) {
        output.supportsRandomAccess = true
        adopt(output)
        return (notes(output), AVAssetReaderOutput.RandomAccessController(output))
    }

    private func captions(
        _ output: AVAssetReaderTrackOutput, _ delegate: (any AVAssetReaderCaptionValidationHandling)?
    ) -> AVAssetReaderOutput.Provider<AVCaptionGroup> {
        let adaptor = AVAssetReaderOutputCaptionAdaptor(assetReaderTrackOutput: output)
        adaptor.validationDelegate = delegate
        return AVAssetReaderOutput.Provider(reader: self, adaptor: adaptor) { adaptor.nextCaptionGroup() }
    }

    public func outputCaptionProvider(
        for output: AVAssetReaderTrackOutput,
        validationDelegate: (any AVAssetReaderCaptionValidationHandling)? = nil
    ) -> sending AVAssetReaderOutput.Provider<AVCaptionGroup> {
        adopt(output)
        return captions(output, validationDelegate)
    }

    public func outputCaptionProviderWithRandomAccess(
        for output: AVAssetReaderTrackOutput,
        validationDelegate: (any AVAssetReaderCaptionValidationHandling)? = nil
    ) -> sending (AVAssetReaderOutput.Provider<AVCaptionGroup>, AVAssetReaderOutput.RandomAccessController) {
        output.supportsRandomAccess = true
        adopt(output)
        return (captions(output, validationDelegate), AVAssetReaderOutput.RandomAccessController(output))
    }
}

extension AVAssetReaderOutput.Provider where Payload == AVCaptionGroup {
    public func captionsNotPresentInPreviousGroups(in captionGroup: AVCaptionGroup) -> [AVCaption] {
        let captions = adaptor as? AVAssetReaderOutputCaptionAdaptor
        return captions?.captionsNotPresentInPreviousGroups(in: captionGroup) ?? []
    }
}

extension AVTimedMetadataGroup {
    public convenience init?(sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>) {
        let made = sampleBuffer.withUnsafeSampleBuffer { AVTimedMetadataGroup(sampleBuffer: $0 as CMSampleBuffer) }
        guard let group = made else { return nil }
        self.init(items: group.items, timeRange: group.timeRange)
    }
}

extension AVMutableMovieTrack {
    public func append(
        _ sampleBuffer: CMReadySampleBuffer<CMSampleBuffer.DynamicContent>
    ) throws -> (decodeTime: CMTime, presentationTime: CMTime) {
        // Sent by hand, as the Swift name of the older call differs between kits.
        typealias Sender = @convention(c) (
            AnyObject, Selector, CMSampleBuffer, UnsafeMutablePointer<CMTime>, UnsafeMutablePointer<CMTime>,
            UnsafeMutablePointer<NSError?>?
        ) -> Bool
        let selector = NSSelectorFromString("appendSampleBuffer:decodeTime:presentationTime:error:")
        guard let method = class_getInstanceMethod(type(of: self), selector) else { throw AVError(.unknown) }
        let send = unsafeBitCast(method_getImplementation(method), to: Sender.self)
        var decodeTime = CMTime.invalid
        var presentationTime = CMTime.invalid
        var failure: NSError?
        let added = sampleBuffer.withUnsafeSampleBuffer {
            send(self, selector, $0, &decodeTime, &presentationTime, &failure)
        }
        guard added else { throw failure ?? AVError(.unknown) as Error }
        return (decodeTime, presentationTime)
    }
}

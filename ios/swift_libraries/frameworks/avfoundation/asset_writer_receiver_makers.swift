// The asset writer's makers of receivers.
//
// Used by games that record with the async writing calls.
// Uses the receivers of the writer's inputs.
//
// Main parts, in order: notes, captions, samples, pixel buffers, tagged pixel buffer groups.

import AVFoundation
import CoreVideo
@_exported import AVFoundation

extension AVAssetWriter {
    private func feed(_ input: AVAssetWriterInput) -> WriterFeed { WriterFeed(self, input, multiPass: false) }

    private func passFeed(_ input: AVAssetWriterInput) -> WriterFeed { WriterFeed(self, input, multiPass: true) }

    public func inputMetadataReceiver(
        for input: AVAssetWriterInput
    ) -> sending AVAssetWriterInput.MetadataReceiver {
        AVAssetWriterInput.MetadataReceiver(feed(input))
    }

    public func inputMetadataReceiverRequestingMultiPass(
        for input: AVAssetWriterInput
    ) -> sending (AVAssetWriterInput.MetadataReceiver, AVAssetWriterInput.MultiPassController) {
        (AVAssetWriterInput.MetadataReceiver(passFeed(input)), AVAssetWriterInput.MultiPassController(input))
    }

    public func inputCaptionReceiver(
        for input: AVAssetWriterInput
    ) -> sending AVAssetWriterInput.CaptionReceiver {
        AVAssetWriterInput.CaptionReceiver(feed(input))
    }

    public func inputCaptionReceiverRequestingMultiPass(
        for input: AVAssetWriterInput
    ) -> sending (AVAssetWriterInput.CaptionReceiver, AVAssetWriterInput.MultiPassController) {
        (AVAssetWriterInput.CaptionReceiver(passFeed(input)), AVAssetWriterInput.MultiPassController(input))
    }

    public func inputReceiver(
        for input: AVAssetWriterInput
    ) -> sending AVAssetWriterInput.SampleBufferReceiver {
        AVAssetWriterInput.SampleBufferReceiver(feed(input))
    }

    public func inputReceiverRequestingMultiPass(
        for input: AVAssetWriterInput
    ) -> sending (AVAssetWriterInput.SampleBufferReceiver, AVAssetWriterInput.MultiPassController) {
        (AVAssetWriterInput.SampleBufferReceiver(passFeed(input)), AVAssetWriterInput.MultiPassController(input))
    }

    public func inputPixelBufferReceiver(
        for input: AVAssetWriterInput, pixelBufferAttributes attributes: CVPixelBufferCreationAttributes?
    ) -> sending AVAssetWriterInput.PixelBufferReceiver {
        AVAssetWriterInput.PixelBufferReceiver(feed(input), attributes)
    }

    public func inputPixelBufferReceiverRequestingMultiPass(
        for input: AVAssetWriterInput, pixelBufferAttributes attributes: CVPixelBufferCreationAttributes?
    ) -> sending (AVAssetWriterInput.PixelBufferReceiver, AVAssetWriterInput.MultiPassController) {
        (
            AVAssetWriterInput.PixelBufferReceiver(passFeed(input), attributes),
            AVAssetWriterInput.MultiPassController(input)
        )
    }

    public func inputTaggedPixelBufferGroupReceiver(
        for input: AVAssetWriterInput, pixelBufferAttributes attributes: CVPixelBufferCreationAttributes?
    ) -> sending AVAssetWriterInput.TaggedPixelBufferGroupReceiver {
        AVAssetWriterInput.TaggedPixelBufferGroupReceiver(feed(input), attributes)
    }

    public func inputTaggedPixelBufferGroupReceiverRequestingMultiPass(
        for input: AVAssetWriterInput, pixelBufferAttributes attributes: CVPixelBufferCreationAttributes?
    ) -> sending (AVAssetWriterInput.TaggedPixelBufferGroupReceiver, AVAssetWriterInput.MultiPassController) {
        (
            AVAssetWriterInput.TaggedPixelBufferGroupReceiver(passFeed(input), attributes),
            AVAssetWriterInput.MultiPassController(input)
        )
    }
}

// Swift forms of starting a video decoder and decoding one frame with a closure.
//
// Used by games that decode video frames themselves.
// Uses VideoToolbox's decompression session calls.
//
// Main parts, in order: making a session with no callback, decoding with a completion closure.

import CoreMedia
import Foundation
@_exported import VideoToolbox

public func VTDecompressionSessionCreate(
    allocator: CFAllocator?, formatDescription videoFormatDescription: CMVideoFormatDescription,
    decoderSpecification videoDecoderSpecification: CFDictionary?,
    imageBufferAttributes destinationImageBufferAttributes: CFDictionary?,
    decompressionSessionOut: UnsafeMutablePointer<VTDecompressionSession?>
) -> OSStatus {
    VTDecompressionSessionCreate(
        allocator: allocator, formatDescription: videoFormatDescription,
        decoderSpecification: videoDecoderSpecification,
        imageBufferAttributes: destinationImageBufferAttributes, outputCallback: nil,
        decompressionSessionOut: decompressionSessionOut)
}

public func VTDecompressionSessionDecodeFrame(
    _ session: VTDecompressionSession, sampleBuffer: CMSampleBuffer, flags decodeFlags: VTDecodeFrameFlags,
    infoFlagsOut: UnsafeMutablePointer<VTDecodeInfoFlags>?,
    completionHandler: @escaping @Sendable (
        _ status: OSStatus, _ infoFlags: VTDecodeInfoFlags, _ imageBuffer: CVImageBuffer?,
        _ taggedBuffers: [CMTaggedBuffer]?, _ presentationTimeStamp: CMTime, _ presentationDuration: CMTime
    ) -> Void
) -> OSStatus {
    VTDecompressionSessionDecodeFrameWithOutputHandler(
        session, sampleBuffer, decodeFlags, infoFlagsOut
    ) { status, infoFlags, imageBuffer, presentationTimeStamp, duration in
        // Only one picture per frame comes out here, so there are never tagged buffers.
        completionHandler(status, infoFlags, imageBuffer, nil, presentationTimeStamp, duration)
    }
}

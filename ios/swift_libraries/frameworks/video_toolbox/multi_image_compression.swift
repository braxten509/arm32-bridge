// Encoding a group of tagged pictures, such as both eyes, as one frame.
//
// Used by games that record two-eye video.
// Uses VideoToolbox's compression session calls and CoreMedia's tagged groups.
//
// Main parts, in order: the call.

import CoreMedia
import Foundation
@_exported import VideoToolbox

private typealias Output = @convention(block) (OSStatus, VTEncodeInfoFlags, CMSampleBuffer?) -> Void
private typealias Encoder = @convention(c) (
    VTCompressionSession, AnyObject, CMTime, CMTime, CFDictionary?,
    UnsafeMutablePointer<VTEncodeInfoFlags>?, Output
) -> OSStatus

public func VTCompressionSessionEncodeMultiImageFrame(
    _ session: VTCompressionSession, taggedBuffers: [CMTaggedBuffer], presentationTimeStamp: CMTime,
    duration: CMTime, frameProperties: CFDictionary?, infoFlagsOut: UnsafeMutablePointer<VTEncodeInfoFlags>?,
    outputHandler: @escaping VTCompressionOutputHandler
) -> OSStatus {
    let name = "VTCompressionSessionEncodeMultiImageFrameWithOutputHandler"
    guard let found = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name),
        let group = _taggedBufferGroup(taggedBuffers)
    else { return -12900 }
    let encode = unsafeBitCast(found, to: Encoder.self)
    let handler: Output = { status, flags, sample in outputHandler(status, flags, sample) }
    return encode(session, group, presentationTimeStamp, duration, frameProperties, infoFlagsOut, handler)
}

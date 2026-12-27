// Format descriptions made from pictures, groups of tagged pictures and timed facts.
//
// Used by games that write their own video or metadata samples.
// Uses CoreMedia's format description calls.
//
// Main parts, in order: pictures, tagged groups, metadata.

import CoreVideo
import Foundation
@_exported import CoreMedia

private func made(_ call: (inout CMFormatDescription?) -> OSStatus) throws -> CMFormatDescription {
    var result: CMFormatDescription?
    try checkMediaStatus(call(&result))
    guard let description = result else { throw CMFormatDescription.Error.allocationFailed }
    return description
}

private func imageFormat(_ image: CVImageBuffer) throws -> CMFormatDescription {
    try made {
        CMVideoFormatDescriptionCreateForImageBuffer(
            allocator: kCFAllocatorDefault, imageBuffer: image, formatDescriptionOut: &$0)
    }
}

extension _CMFormatDescriptionInitTrampoline {
    public init(imageBuffer: CVImageBuffer) throws {
        self.init(referencing: try imageFormat(imageBuffer))
    }

    public init(pixelBuffer: CVReadOnlyPixelBuffer) {
        // A live pixel buffer always has a picture format, so failure here means memory ran out.
        self.init(referencing: pixelBuffer.withUnsafeBuffer { try! imageFormat($0) })
    }

    public init(pixelBuffer: borrowing CVMutablePixelBuffer) {
        self.init(referencing: pixelBuffer.withUnsafeBuffer { try! imageFormat($0) })
    }

    public init(taggedBuffers: [CMTaggedBuffer]) {
        self.init(referencing: taggedGroupFormat(taggedBuffers)!)
    }

    public init(taggedBuffers: [CMTaggedBuffer], extensions: CMFormatDescription.Extensions?) {
        self.init(referencing: taggedGroupFormat(taggedBuffers, extensions: extensions?.dictionary)!)
    }

    public init(taggedBuffers: [CMTaggedDynamicBuffer], extensions: CMFormatDescription.Extensions? = nil) {
        self.init(taggedBuffers: taggedBuffers.map { $0.taggedBuffer }, extensions: extensions)
    }

    public init(metadataFormatType: CMFormatDescription.MediaSubType) throws {
        self.init(referencing: try made {
            CMMetadataFormatDescriptionCreateWithKeys(
                allocator: kCFAllocatorDefault, metadataType: metadataFormatType.rawValue, keys: nil,
                formatDescriptionOut: &$0)
        })
    }

    public init(boxedMetadataKeys: [[String: CFPropertyList]]) throws {
        self.init(referencing: try made {
            CMMetadataFormatDescriptionCreateWithKeys(
                allocator: kCFAllocatorDefault, metadataType: kCMMetadataFormatType_Boxed,
                keys: boxedMetadataKeys as CFArray, formatDescriptionOut: &$0)
        })
    }

    public init(boxedMetadataSpecifications: [[String: CFPropertyList]]) throws {
        self.init(referencing: try made {
            CMMetadataFormatDescriptionCreateWithMetadataSpecifications(
                allocator: kCFAllocatorDefault, metadataType: kCMMetadataFormatType_Boxed,
                metadataSpecifications: boxedMetadataSpecifications as CFArray, formatDescriptionOut: &$0)
        })
    }

    public init(
        sourceMetadata: CMMetadataFormatDescription, specifications: [[String: CFPropertyList]]
    ) throws {
        self.init(referencing: try made {
            CMMetadataFormatDescriptionCreateWithMetadataFormatDescriptionAndMetadataSpecifications(
                allocator: kCFAllocatorDefault, sourceDescription: sourceMetadata,
                metadataSpecifications: specifications as CFArray, formatDescriptionOut: &$0)
        })
    }

    public init(
        sourceMetadata: CMMetadataFormatDescription, otherSourceDescription: CMMetadataFormatDescription
    ) throws {
        self.init(referencing: try made {
            CMMetadataFormatDescriptionCreateByMergingMetadataFormatDescriptions(
                allocator: kCFAllocatorDefault, sourceDescription: sourceMetadata,
                otherSourceDescription: otherSourceDescription, formatDescriptionOut: &$0)
        })
    }
}

extension _CMSampleBufferInitTrampoline {
    public init(
        taggedBuffers: [CMTaggedBuffer], presentationTimeStamp: CMTime, duration: CMTime,
        formatDescription: CMTaggedBufferGroupFormatDescription
    ) {
        self.init(
            referencing: taggedGroupSample(
                taggedBuffers, at: presentationTimeStamp, duration: duration, format: formatDescription)!)
    }
}

extension CMSampleBuffer {
    public var taggedBuffers: [CMTaggedBuffer]? {
        let found = taggedContents(of: self)
        return found.isEmpty ? nil : found
    }
}

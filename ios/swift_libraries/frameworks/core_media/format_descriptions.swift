// Making media format descriptions.
//
// Used by games that decode or build their own audio and video samples.
// Uses CoreMedia's format description calls.
//
// Main parts, in order: errors, the making protocol, general, audio and video makers.

import CoreAudio
import Foundation
@_exported import CoreMedia

public protocol _CMFormatDescriptionInitTrampoline: _CMInitTrampoline where T == CMFormatDescription {}

extension CMFormatDescription: _CMFormatDescriptionInitTrampoline {
    public typealias T = CMFormatDescription
}

extension CMFormatDescription {
    public struct Error: Sendable {
        public static let invalidParameter = mediaError(-12710)
        public static let allocationFailed = mediaError(-12711)
        public static let valueNotAvailable = mediaError(-12718)
    }
}

private func made(_ call: (inout CMFormatDescription?) -> OSStatus) throws -> CMFormatDescription {
    var result: CMFormatDescription?
    try checkMediaStatus(call(&result))
    guard let description = result else { throw CMFormatDescription.Error.allocationFailed }
    return description
}

extension _CMFormatDescriptionInitTrampoline {
    public init(
        mediaType: CMFormatDescription.MediaType, mediaSubType: CMFormatDescription.MediaSubType,
        extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        self.init(referencing: try made {
            CMFormatDescriptionCreate(
                allocator: kCFAllocatorDefault, mediaType: mediaType.rawValue, mediaSubType: mediaSubType.rawValue,
                extensions: extensions?.dictionary, formatDescriptionOut: &$0)
        })
    }

    public init(
        audioStreamBasicDescription: AudioStreamBasicDescription, layoutSize: Int,
        layout: UnsafePointer<AudioChannelLayout>?, magicCookie: Data?,
        extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        var stream = audioStreamBasicDescription
        let cookie = magicCookie ?? Data()
        self.init(referencing: try made { result in
            cookie.withUnsafeBytes { bytes in
                CMAudioFormatDescriptionCreate(
                    allocator: kCFAllocatorDefault, asbd: &stream, layoutSize: layoutSize, layout: layout,
                    magicCookieSize: bytes.count, magicCookie: bytes.baseAddress,
                    extensions: extensions?.dictionary, formatDescriptionOut: &result)
            }
        })
    }

    public init(
        audioStreamBasicDescription: AudioStreamBasicDescription, layout: ManagedAudioChannelLayout? = nil,
        magicCookie: Data? = nil, extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        if let layout = layout {
            self = try layout.withUnsafePointer { pointer in
                try Self(
                    audioStreamBasicDescription: audioStreamBasicDescription,
                    layoutSize: layout.sizeInBytes, layout: pointer,
                    magicCookie: magicCookie, extensions: extensions)
            }
        } else {
            try self.init(
                audioStreamBasicDescription: audioStreamBasicDescription, layoutSize: 0, layout: nil,
                magicCookie: magicCookie, extensions: extensions)
        }
    }

    public init(audioFormatDescriptionArray: [CMAudioFormatDescription]) throws {
        self.init(referencing: try made {
            CMAudioFormatDescriptionCreateSummary(
                allocator: kCFAllocatorDefault, formatDescriptionArray: audioFormatDescriptionArray as CFArray,
                flags: 0, formatDescriptionOut: &$0)
        })
    }

    public init(
        videoCodecType: CMFormatDescription.MediaSubType, width: Int, height: Int,
        extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        self.init(referencing: try made {
            CMVideoFormatDescriptionCreate(
                allocator: kCFAllocatorDefault, codecType: videoCodecType.rawValue, width: Int32(width),
                height: Int32(height), extensions: extensions?.dictionary, formatDescriptionOut: &$0)
        })
    }

    public init(h264ParameterSets: [Data], nalUnitHeaderLength: Int = 4) throws {
        self.init(referencing: try made { result in
            withParameterSets(h264ParameterSets) { pointers, sizes in
                CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: kCFAllocatorDefault, parameterSetCount: h264ParameterSets.count,
                    parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: Int32(nalUnitHeaderLength), formatDescriptionOut: &result)
            }
        })
    }

    public init(
        hevcParameterSets: [Data], nalUnitHeaderLength: Int = 4, extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        self.init(referencing: try made { result in
            withParameterSets(hevcParameterSets) { pointers, sizes in
                CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                    allocator: kCFAllocatorDefault, parameterSetCount: hevcParameterSets.count,
                    parameterSetPointers: pointers, parameterSetSizes: sizes,
                    nalUnitHeaderLength: Int32(nalUnitHeaderLength), extensions: extensions?.dictionary,
                    formatDescriptionOut: &result)
            }
        })
    }

    public init(
        muxedStreamType: CMFormatDescription.MediaSubType, extensions: CMFormatDescription.Extensions? = nil
    ) throws {
        self.init(referencing: try made {
            CMMuxedFormatDescriptionCreate(
                allocator: kCFAllocatorDefault, muxType: muxedStreamType.rawValue,
                extensions: extensions?.dictionary, formatDescriptionOut: &$0)
        })
    }
}

// The C calls want arrays of pointers that all stay valid at once, so the sets are copied first.
private func withParameterSets<R>(
    _ sets: [Data], _ body: (UnsafeMutablePointer<UnsafePointer<UInt8>>, UnsafeMutablePointer<Int>) -> R
) -> R {
    var copies = sets.map { set -> UnsafePointer<UInt8> in
        let copy = UnsafeMutablePointer<UInt8>.allocate(capacity: max(set.count, 1))
        set.copyBytes(to: copy, count: set.count)
        return UnsafePointer(copy)
    }
    var sizes = sets.map { $0.count }
    defer { copies.forEach { $0.deallocate() } }
    return copies.withUnsafeMutableBufferPointer { pointers in
        sizes.withUnsafeMutableBufferPointer { lengths in
            body(pointers.baseAddress!, lengths.baseAddress!)
        }
    }
}

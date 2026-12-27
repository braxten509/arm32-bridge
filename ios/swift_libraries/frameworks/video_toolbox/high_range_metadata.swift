// Working out the extra brightness facts each frame of high dynamic range video carries.
//
// Used by games that export high dynamic range video.
// Uses VideoToolbox's metadata generation session calls; a phone without them answers with an error.
//
// Main parts, in order: the session, its formats, attaching facts to a frame.

import CoreVideo
import Foundation
@_exported import VideoToolbox

private typealias Maker = @convention(c) (
    CFAllocator?, Float, CFDictionary?, UnsafeMutablePointer<Unmanaged<AnyObject>?>
) -> OSStatus
private typealias Attacher = @convention(c) (AnyObject, CVPixelBuffer, Bool) -> OSStatus

private func symbol<Function>(_ name: String, as type: Function.Type) -> Function? {
    guard let found = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
    return unsafeBitCast(found, to: Function.self)
}

private func toolboxError(_ status: Int) -> NSError { NSError(domain: NSOSStatusErrorDomain, code: status) }

public class VTHDRPerFrameMetadataGenerationSession {
    public enum HDRFormat: Int, Sendable {
        case dolbyVision
    }

    private let session: AnyObject

    public init(framesPerSecond: Float, hdrFormats: [HDRFormat]? = nil) throws {
        guard let make = symbol("VTHDRPerFrameMetadataGenerationSessionCreate", as: Maker.self) else {
            throw toolboxError(-12900)
        }
        let options: NSDictionary? = hdrFormats.map { formats in
            ["HDRFormats": formats.map { _ in "DolbyVision" }] as NSDictionary
        }
        var made: Unmanaged<AnyObject>?
        let status = make(kCFAllocatorDefault, framesPerSecond, options, &made)
        guard status == 0, let session = made?.takeRetainedValue() else { throw toolboxError(Int(status)) }
        self.session = session
    }

    public func attachMetadata(to pixelBuffer: CVPixelBuffer, sceneChange: Bool = false) throws {
        let name = "VTHDRPerFrameMetadataGenerationSessionAttachMetadata"
        guard let attach = symbol(name, as: Attacher.self) else { throw toolboxError(-12900) }
        let status = attach(session, pixelBuffer, sceneChange)
        if status != 0 { throw toolboxError(Int(status)) }
    }
}

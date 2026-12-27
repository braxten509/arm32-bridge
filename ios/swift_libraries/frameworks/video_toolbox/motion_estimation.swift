// Finding how blocks of one picture moved compared with another.
//
// Used by games that analyse video motion.
// Uses VideoToolbox's motion estimation session calls; a phone without them answers with an error.
//
// Main parts, in order: calling C, the choices, making a session, its settings, estimating motion.

import CoreVideo
import Foundation
@_exported import VideoToolbox

private func symbol<Function>(_ name: String, as type: Function.Type) -> Function? {
    guard let found = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
    return unsafeBitCast(found, to: Function.self)
}

private func toolboxError(_ status: Int) -> NSError { NSError(domain: NSOSStatusErrorDomain, code: status) }

private let unsupported = -12900

private typealias Maker = @convention(c) (
    CFAllocator?, CFDictionary?, UInt32, UInt32, UnsafeMutablePointer<Unmanaged<AnyObject>?>
) -> OSStatus
private typealias Ender = @convention(c) (AnyObject) -> Void
private typealias PropertyReader = @convention(c) (
    AnyObject, CFString, CFAllocator?, UnsafeMutablePointer<Unmanaged<AnyObject>?>
) -> OSStatus
private typealias PropertyWriter = @convention(c) (AnyObject, CFString, AnyObject?) -> OSStatus
private typealias AttributesReader = @convention(c) (
    AnyObject, UnsafeMutablePointer<Unmanaged<CFDictionary>?>
) -> OSStatus
private typealias Output = @convention(block) (OSStatus, UInt32, CFDictionary?, CVPixelBuffer?) -> Void
private typealias Estimator = @convention(c) (
    AnyObject, CVPixelBuffer, CVPixelBuffer, UInt32, CFDictionary?, Output
) -> OSStatus

public final class VTMotionEstimationSession: @unchecked Sendable {
    public enum BlockSize: Int, Sendable {
        case blockSize16x16
        case blockSize4x4

        var side: Int { self == .blockSize4x4 ? 4 : 16 }
    }

    public struct FrameFlags: OptionSet, Sendable {
        public var rawValue: UInt32

        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let currentBufferWillBeNextReferenceBuffer = FrameFlags(rawValue: 1)
    }

    public struct Motion: Sendable {
        public var _motionVector: CVReadOnlyPixelBuffer

        public var motionVector: CVReadOnlyPixelBuffer { _motionVector }
    }

    private let session: AnyObject

    public init(
        width: UInt32, height: UInt32, motionVectorSize: BlockSize = .blockSize16x16,
        useMultiPassSearch: Bool = false, label: String? = nil
    ) throws {
        guard let make = symbol("VTMotionEstimationSessionCreate", as: Maker.self) else {
            throw toolboxError(unsupported)
        }
        var made: Unmanaged<AnyObject>?
        let status = make(kCFAllocatorDefault, nil, width, height, &made)
        guard status == 0, let session = made?.takeRetainedValue() else { throw toolboxError(Int(status)) }
        self.session = session
        try set("MotionVectorSize", NSNumber(value: motionVectorSize.side))
        if useMultiPassSearch { try set("UseMultiPassSearch", kCFBooleanTrue) }
        if let label = label { try set("Label", label as NSString) }
    }

    deinit { symbol("VTMotionEstimationSessionInvalidate", as: Ender.self)?(session) }

    private func set(_ key: String, _ value: AnyObject) throws {
        guard let write = symbol("VTSessionSetProperty", as: PropertyWriter.self) else {
            throw toolboxError(unsupported)
        }
        let status = write(session, key as CFString, value)
        if status != 0 { throw toolboxError(Int(status)) }
    }

    private func property(_ key: String) -> AnyObject? {
        guard let read = symbol("VTSessionCopyProperty", as: PropertyReader.self) else { return nil }
        var found: Unmanaged<AnyObject>?
        guard read(session, key as CFString, kCFAllocatorDefault, &found) == 0 else { return nil }
        return found?.takeRetainedValue()
    }

    public final var label: String? { property("Label") as? String }

    public final var motionVectorSize: BlockSize {
        get throws {
            guard let side = property("MotionVectorSize") as? NSNumber else { throw toolboxError(unsupported) }
            return side.intValue == 4 ? .blockSize4x4 : .blockSize16x16
        }
    }

    public final var useMultiPassSearch: Bool { (property("UseMultiPassSearch") as? NSNumber)?.boolValue ?? false }

    public final var sourcePixelBufferAttributes: [String: any Sendable] {
        let name = "VTMotionEstimationSessionCopySourcePixelBufferAttributes"
        var found: Unmanaged<CFDictionary>?
        guard let read = symbol(name, as: AttributesReader.self), read(session, &found) == 0,
            let entries = found?.takeRetainedValue() as NSDictionary? as? [String: Any]
        else { return [:] }
        // Property list values never change once made, so they may cross threads.
        return entries.mapValues { unsafeBitCast($0 as AnyObject, to: (any Sendable).self) }
    }

    public final func motion(
        of currentImage: CVReadOnlyPixelBuffer, comparedTo referenceImage: CVReadOnlyPixelBuffer,
        flags: FrameFlags = .init(rawValue: 0)
    ) async throws -> Motion {
        let name = "VTMotionEstimationSessionEstimateMotionVectors"
        guard let estimate = symbol(name, as: Estimator.self) else { throw toolboxError(unsupported) }
        return try await withCheckedThrowingContinuation { continuation in
            let answer: Output = { status, _, _, vectors in
                if status == 0, let vectors = vectors {
                    let pixels = CVReadOnlyPixelBuffer(unsafeBuffer: vectors)
                    continuation.resume(returning: Motion(_motionVector: pixels))
                } else {
                    continuation.resume(throwing: toolboxError(Int(status)))
                }
            }
            let status = referenceImage.withUnsafeBuffer { reference in
                currentImage.withUnsafeBuffer { current in
                    estimate(session, reference, current, flags.rawValue, nil, answer)
                }
            }
            // A call that is refused never answers through the block.
            if status != 0 { continuation.resume(throwing: toolboxError(Int(status))) }
        }
    }
}

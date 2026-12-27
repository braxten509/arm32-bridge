// Attachments on media objects: the older dictionary view and the typed keys of later systems.
//
// Used by games that mark samples, for instance to trim them or to say why a frame was dropped.
// Uses CoreMedia's and CoreVideo's attachment calls.
//
// Main parts, in order: shared names, the older view, C bearers, value kinds, the typed keys.

import CoreVideo
import Foundation
import simd
@_exported import CoreMedia

public typealias CMAttachmentValueRepresentable = CVAttachmentValueRepresentable
public typealias CMAttachmentRawValue = CVAttachmentRawValue
public typealias CMAttachmentPropagationMode = CVAttachmentMode
public typealias CMAttachmentKeyDefinitions = CVAttachmentKeyDefinitions
public typealias CMAttachmentAccess = CVAttachmentAccess
public typealias CMAttachmentContainer = CVAttachmentContainer

public protocol CMAttachmentBearerProtocol {
    var attachments: CMAttachmentBearerAttachments { get }

    func propagateAttachments<T>(to destination: T) where T: CMAttachmentBearerProtocol
}

public struct CMAttachmentBearerAttachments {
    public enum Value {
        case shouldNotPropagate(Any)
        case shouldPropagate(Any)

        public var value: Any {
            switch self {
            case .shouldNotPropagate(let value), .shouldPropagate(let value): return value
            }
        }

        public var mode: Mode {
            switch self {
            case .shouldNotPropagate: return .shouldNotPropagate
            case .shouldPropagate: return .shouldPropagate
            }
        }
    }

    public enum Mode: Sendable {
        case shouldNotPropagate
        case shouldPropagate

        public init?(rawValue: CMAttachmentMode) {
            switch rawValue {
            case kCMAttachmentMode_ShouldNotPropagate: self = .shouldNotPropagate
            case kCMAttachmentMode_ShouldPropagate: self = .shouldPropagate
            default: return nil
            }
        }

        public var rawValue: CMAttachmentMode {
            // Comparing with == would ask for this very value.
            switch self {
            case .shouldPropagate: return kCMAttachmentMode_ShouldPropagate
            case .shouldNotPropagate: return kCMAttachmentMode_ShouldNotPropagate
            }
        }
    }

    let bearer: any CVRawAttachmentBearer

    public subscript(key: String) -> Value? {
        get {
            bearer.rawAttachment(for: key as CFString).map {
                $0.mode == .shouldPropagate ? .shouldPropagate($0.value) : .shouldNotPropagate($0.value)
            }
        }
        nonmutating set(newValue) {
            let mode: CVAttachmentMode = newValue?.mode == .shouldPropagate ? .shouldPropagate : .shouldNotPropagate
            bearer.setRawAttachment(newValue.map { $0.value as AnyObject }, for: key as CFString, mode: mode)
        }
    }

    public func removeAll() { bearer.removeAllRawAttachments() }

    public var nonPropagated: [String: Any] { bearer.rawAttachments(mode: .shouldNotPropagate) }

    public var propagated: [String: Any] { bearer.rawAttachments(mode: .shouldPropagate) }

    public func merge(_ attachments: [String: Any], mode: Mode) {
        for (key, value) in attachments {
            self[key] = mode == .shouldPropagate ? .shouldPropagate(value) : .shouldNotPropagate(value)
        }
    }
}

extension CMAttachmentBearerAttachments.Mode: RawRepresentable {}

extension CMAttachmentBearerAttachments {
    public subscript(key: CMSampleBuffer.AttachmentKey) -> Value? {
        get { self[key.rawValue as String] }
        nonmutating set(newValue) { self[key.rawValue as String] = newValue }
    }
}

extension CMAttachmentBearerProtocol {
    fileprivate func handOn<T: CMAttachmentBearerProtocol>(to destination: T) {
        destination.attachments.merge(attachments.propagated, mode: .shouldPropagate)
    }
}

extension CMBlockBuffer: CMAttachmentBearerProtocol {
    public var attachments: CMAttachmentBearerAttachments {
        get { CMAttachmentBearerAttachments(bearer: self) }
        _modify {
            var view = CMAttachmentBearerAttachments(bearer: self)
            yield &view
        }
    }

    public func propagateAttachments<T>(to destination: T) where T: CMAttachmentBearerProtocol {
        handOn(to: destination)
    }
}

extension CMSampleBuffer: CMAttachmentBearerProtocol {
    public var attachments: CMAttachmentBearerAttachments {
        get { CMAttachmentBearerAttachments(bearer: self) }
        _modify {
            var view = CMAttachmentBearerAttachments(bearer: self)
            yield &view
        }
    }

    public func propagateAttachments<T>(to destination: T) where T: CMAttachmentBearerProtocol {
        handOn(to: destination)
    }
}

extension CVBuffer: CMAttachmentBearerProtocol {
    public var attachments: CMAttachmentBearerAttachments {
        get { CMAttachmentBearerAttachments(bearer: self) }
        _modify {
            var view = CMAttachmentBearerAttachments(bearer: self)
            yield &view
        }
    }

    public func propagateAttachments<T>(to destination: T) where T: CMAttachmentBearerProtocol {
        handOn(to: destination)
    }
}

private func mediaAttachment(_ bearer: AnyObject, _ key: CFString) -> (value: AnyObject, mode: CVAttachmentMode)? {
    var mode: CMAttachmentMode = kCMAttachmentMode_ShouldNotPropagate
    let found = CMGetAttachment(bearer, key: key, attachmentModeOut: &mode) as AnyObject?
    let kind: CVAttachmentMode = mode == kCMAttachmentMode_ShouldPropagate ? .shouldPropagate : .shouldNotPropagate
    return found.map { (value: $0, mode: kind) }
}

private func setMediaAttachment(_ bearer: AnyObject, _ value: AnyObject?, _ key: CFString, _ mode: CVAttachmentMode) {
    guard let value = value else {
        CMRemoveAttachment(bearer, key: key)
        return
    }
    let kind = mode == .shouldPropagate ? kCMAttachmentMode_ShouldPropagate : kCMAttachmentMode_ShouldNotPropagate
    CMSetAttachment(bearer, key: key, value: value, attachmentMode: kind)
}

private func mediaAttachments(_ bearer: AnyObject, _ mode: CVAttachmentMode) -> [String: AnyObject] {
    let kind = mode == .shouldPropagate ? kCMAttachmentMode_ShouldPropagate : kCMAttachmentMode_ShouldNotPropagate
    let found = CMCopyDictionaryOfAttachments(allocator: kCFAllocatorDefault, target: bearer, attachmentMode: kind)
    return (found as NSDictionary?) as? [String: AnyObject] ?? [:]
}

extension CMBlockBuffer: CVRawAttachmentBearer {
    public func rawAttachment(for key: CFString) -> (value: AnyObject, mode: CVAttachmentMode)? {
        mediaAttachment(self, key)
    }

    public func setRawAttachment(_ value: AnyObject?, for key: CFString, mode: CVAttachmentMode) {
        setMediaAttachment(self, value, key, mode)
    }

    public func rawAttachments(mode: CVAttachmentMode) -> [String: AnyObject] { mediaAttachments(self, mode) }

    public func removeAllRawAttachments() { CMRemoveAllAttachments(self) }
}

extension CMSampleBuffer: CVRawAttachmentBearer {
    public func rawAttachment(for key: CFString) -> (value: AnyObject, mode: CVAttachmentMode)? {
        mediaAttachment(self, key)
    }

    public func setRawAttachment(_ value: AnyObject?, for key: CFString, mode: CVAttachmentMode) {
        setMediaAttachment(self, value, key, mode)
    }

    public func rawAttachments(mode: CVAttachmentMode) -> [String: AnyObject] { mediaAttachments(self, mode) }

    public func removeAllRawAttachments() { CMRemoveAllAttachments(self) }
}

extension CMTime: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> CMTime? {
        (repr.object as? NSDictionary).map { CMTimeMakeFromDictionary($0 as CFDictionary) }
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue {
        CVAttachmentRawValue(CMTimeCopyAsDictionary(self, allocator: kCFAllocatorDefault)! as NSDictionary)
    }
}

extension CMTimeRange: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> CMTimeRange? {
        (repr.object as? NSDictionary).map { CMTimeRangeMakeFromDictionary($0 as CFDictionary) }
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue {
        CVAttachmentRawValue(CMTimeRangeCopyAsDictionary(self, allocator: kCFAllocatorDefault)! as NSDictionary)
    }
}

extension CVAttachmentValueRepresentable where Self: RawRepresentable, RawValue == String {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Self? {
        (repr.object as? String).flatMap { Self(rawValue: $0) }
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue {
        CVAttachmentRawValue(rawValue as NSString)
    }
}

public enum CMDroppedFrameReason: String, Sendable, Hashable, CMAttachmentValueRepresentable {
    case frameWasLate = "FrameWasLate"
    case outOfBuffers = "OutOfBuffers"
    case discontinuity = "Discontinuity"

    public enum Info: String, Sendable, Hashable, CMAttachmentValueRepresentable {
        case cameraModeSwitch = "CameraModeSwitch"
    }
}

public enum CMStillImageLensStabilization: String, Sendable, Hashable, CMAttachmentValueRepresentable {
    case active = "Active"
    case outOfRange = "OutOfRange"
    case unavailable = "Unavailable"
    case off = "Off"
}

public struct CMCustomNotificationInfo: Sendable, ExpressibleByDictionaryLiteral, CMAttachmentValueRepresentable {
    public var userInfo: [String: any Sendable]

    public init(userInfo: [String: any Sendable]) { self.userInfo = userInfo }

    public init(dictionaryLiteral elements: (String, any Sendable)...) {
        userInfo = Dictionary(elements, uniquingKeysWith: { _, last in last })
    }

    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> CMCustomNotificationInfo? {
        guard let stored = repr.object as? [String: Any] else { return nil }
        // Values read back from a buffer are never changed, so they may cross threads.
        return CMCustomNotificationInfo(userInfo: stored.mapValues { unsafeBitCast($0, to: (any Sendable).self) })
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue {
        CVAttachmentRawValue(userInfo as NSDictionary)
    }
}

public struct CMCameraIntrinsicMatrix: Sendable, Equatable, CMAttachmentValueRepresentable {
    public var matrix: simd_float3x3

    public init(matrix: simd_float3x3) { self.matrix = matrix }

    public static func makeFromRawAttachmentValue(_ repr: CMAttachmentRawValue) -> CMCameraIntrinsicMatrix? {
        guard let data = repr.object as? Data, data.count >= MemoryLayout<simd_float3x3>.size else { return nil }
        return CMCameraIntrinsicMatrix(matrix: data.withUnsafeBytes { $0.loadUnaligned(as: simd_float3x3.self) })
    }

    public var rawAttachmentValueRepresentation: CMAttachmentRawValue {
        CVAttachmentRawValue(withUnsafeBytes(of: matrix) { Data($0) } as NSData)
    }

    public static func == (a: CMCameraIntrinsicMatrix, b: CMCameraIntrinsicMatrix) -> Bool {
        a.matrix.columns.0 == b.matrix.columns.0 && a.matrix.columns.1 == b.matrix.columns.1
            && a.matrix.columns.2 == b.matrix.columns.2
    }
}

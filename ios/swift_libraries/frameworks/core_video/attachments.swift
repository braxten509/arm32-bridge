// Values hung on video and sample buffers, read and written through typed keys.
//
// Used by games that tag frames or samples, and by CoreMedia's Swift side.
// Uses the CVBuffer attachment calls.
//
// Main parts, in order: raw values, value kinds, keys, the bearer of attachments, typed access.

import CoreFoundation
import Foundation
@_exported import CoreVideo

/// An attachment as it lies on a buffer: an object the C side understands.
public struct CVAttachmentRawValue: @unchecked Sendable {
    public let object: AnyObject

    public init(_ object: AnyObject) { self.object = object }
}

public protocol CVAttachmentValueRepresentable {
    static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Self?

    var rawAttachmentValueRepresentation: CVAttachmentRawValue { get }
}

extension Bool: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Bool? {
        (repr.object as? NSNumber)?.boolValue
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue {
        CVAttachmentRawValue(self ? kCFBooleanTrue : kCFBooleanFalse)
    }
}

extension Int: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Int? {
        (repr.object as? NSNumber)?.intValue
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(NSNumber(value: self)) }
}

extension Int16: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Int16? {
        (repr.object as? NSNumber)?.int16Value
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(NSNumber(value: self)) }
}

extension Float: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Float? {
        (repr.object as? NSNumber)?.floatValue
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(NSNumber(value: self)) }
}

extension Double: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Double? {
        (repr.object as? NSNumber)?.doubleValue
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(NSNumber(value: self)) }
}

extension String: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> String? {
        repr.object as? String
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(self as NSString) }
}

extension Data: CVAttachmentValueRepresentable {
    public static func makeFromRawAttachmentValue(_ repr: CVAttachmentRawValue) -> Data? {
        repr.object as? Data
    }

    public var rawAttachmentValueRepresentation: CVAttachmentRawValue { CVAttachmentRawValue(self as NSData) }
}

/// Whether a key's value travels on to buffers made from this one.
public protocol CVAttachmentModePreference {
    static var mode: CVAttachmentMode { get }
}

public enum CVAttachmentModePreferenceShouldPropagate: CVAttachmentModePreference {
    public static var mode: CVAttachmentMode { .shouldPropagate }
}

public enum CVAttachmentModePreferenceShouldNotPropagate: CVAttachmentModePreference {
    public static var mode: CVAttachmentMode { .shouldNotPropagate }
}

public protocol CVAttachmentKeyDefinitions {}

extension CVAttachmentKeyDefinitions {
    public typealias ShouldPropagate = CVAttachmentModePreferenceShouldPropagate
    public typealias ShouldNotPropagate = CVAttachmentModePreferenceShouldNotPropagate
}

public struct CVAttachmentKeyDefinition<ModePreference, Value>: @unchecked Sendable
where ModePreference: CVAttachmentModePreference, Value: CVAttachmentValueRepresentable {
    public let name: CFString

    public init(_ name: CFString) { self.name = name }
}

public struct CVAttachmentKeyDefinitionWithDefault<ModePreference, Value>: @unchecked Sendable
where ModePreference: CVAttachmentModePreference, Value: CVAttachmentValueRepresentable {
    public let name: CFString
    public let defaultValue: Value

    public init(_ name: CFString, defaultValue: Value) {
        self.name = name
        self.defaultValue = defaultValue
    }
}

/// An object attachments can be hung on.
public protocol CVRawAttachmentBearer: AnyObject {
    func rawAttachment(for key: CFString) -> (value: AnyObject, mode: CVAttachmentMode)?
    func setRawAttachment(_ value: AnyObject?, for key: CFString, mode: CVAttachmentMode)
    func rawAttachments(mode: CVAttachmentMode) -> [String: AnyObject]
    func removeAllRawAttachments()
}

extension CVBuffer: CVRawAttachmentBearer {
    public func rawAttachment(for key: CFString) -> (value: AnyObject, mode: CVAttachmentMode)? {
        var mode = CVAttachmentMode.shouldNotPropagate
        guard let found = CVBufferCopyAttachment(self, key, &mode) else { return nil }
        return (value: found as AnyObject, mode: mode)
    }

    public func setRawAttachment(_ value: AnyObject?, for key: CFString, mode: CVAttachmentMode) {
        if let value = value {
            CVBufferSetAttachment(self, key, value, mode)
        } else {
            CVBufferRemoveAttachment(self, key)
        }
    }

    public func rawAttachments(mode: CVAttachmentMode) -> [String: AnyObject] {
        (CVBufferCopyAttachments(self, mode) as NSDictionary?) as? [String: AnyObject] ?? [:]
    }

    public func removeAllRawAttachments() { CVBufferRemoveAllAttachments(self) }
}

/// The attachments of one buffer, seen through the keys of one list.
public struct CVAttachmentAccess<KeyDefinitions> where KeyDefinitions: CVAttachmentKeyDefinitions {
    public let bearer: any CVRawAttachmentBearer

    public init(_ bearer: any CVRawAttachmentBearer) { self.bearer = bearer }

    private func value<Value: CVAttachmentValueRepresentable>(_ name: CFString) -> Value? {
        bearer.rawAttachment(for: name).flatMap {
            Value.makeFromRawAttachmentValue(CVAttachmentRawValue($0.value))
        }
    }

    public subscript<Mode, Value>(_ key: CVAttachmentKeyDefinition<Mode, Value>) -> Value? {
        get { value(key.name) }
        nonmutating set {
            bearer.setRawAttachment(newValue?.rawAttachmentValueRepresentation.object, for: key.name, mode: Mode.mode)
        }
    }

    public subscript<Mode, Value>(_ key: CVAttachmentKeyDefinitionWithDefault<Mode, Value>) -> Value {
        get { value(key.name) ?? key.defaultValue }
        nonmutating set {
            bearer.setRawAttachment(newValue.rawAttachmentValueRepresentation.object, for: key.name, mode: Mode.mode)
        }
    }

    public subscript(rawKey key: String) -> CVAttachmentRawValue? {
        get { bearer.rawAttachment(for: key as CFString).map { CVAttachmentRawValue($0.value) } }
        nonmutating set {
            bearer.setRawAttachment(newValue?.object, for: key as CFString, mode: .shouldPropagate)
        }
    }

    public var propagated: [String: AnyObject] { bearer.rawAttachments(mode: .shouldPropagate) }

    public var nonPropagated: [String: AnyObject] { bearer.rawAttachments(mode: .shouldNotPropagate) }

    public func removeAll() { bearer.removeAllRawAttachments() }
}

/// A value that carries attachments of its own list of keys.
public protocol CVAttachmentContainer {
    associatedtype KeyDefinitions: CVAttachmentKeyDefinitions

    var attachments: CVAttachmentAccess<KeyDefinitions> { get }
}

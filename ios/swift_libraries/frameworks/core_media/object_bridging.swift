// The shared pieces that let CoreMedia's objects and name lists act like Swift types.
//
// Used by the other CoreMedia files.
// Uses CoreFoundation's bridging.
//
// Main parts, in order: making an object from another, bridging named values, error making.

import Foundation
@_exported import CoreMedia

public protocol _CMInitTrampoline<T> {
    associatedtype T: AnyObject
    init(referencing: T)
}

extension _CMInitTrampoline {
    public init(referencing: T) {
        self = referencing as! Self
    }
}

public protocol _CMObjectiveCBridgeableWithRawValue: Hashable, RawRepresentable, _ObjectiveCBridgeable {}

extension _CMObjectiveCBridgeableWithRawValue where RawValue: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(rawValue) }
}

extension _CMObjectiveCBridgeableWithRawValue where RawValue == CFString, _ObjectiveCType == CFString {
    public func _bridgeToObjectiveC() -> CFString { rawValue }

    public static func _forceBridgeFromObjectiveC(_ source: CFString, result: inout Self?) {
        result = Self(rawValue: source)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: CFString, result: inout Self?) -> Bool {
        result = Self(rawValue: source)
        return result != nil
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: CFString?) -> Self {
        Self(rawValue: source!)!
    }
}

extension _CMObjectiveCBridgeableWithRawValue
where RawValue: _ObjectiveCBridgeable, _ObjectiveCType == RawValue._ObjectiveCType {
    public func _bridgeToObjectiveC() -> _ObjectiveCType { rawValue._bridgeToObjectiveC() }

    public static func _forceBridgeFromObjectiveC(_ source: _ObjectiveCType, result: inout Self?) {
        result = Self(rawValue: RawValue._unconditionallyBridgeFromObjectiveC(source))
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: _ObjectiveCType, result: inout Self?) -> Bool {
        result = Self(rawValue: RawValue._unconditionallyBridgeFromObjectiveC(source))
        return result != nil
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: _ObjectiveCType?) -> Self {
        Self(rawValue: RawValue._unconditionallyBridgeFromObjectiveC(source))!
    }
}

func mediaError(_ status: Int) -> NSError {
    NSError(domain: NSOSStatusErrorDomain, code: status, userInfo: nil)
}

func checkMediaStatus(_ status: OSStatus) throws {
    if status != 0 { throw mediaError(Int(status)) }
}

// Compares, saves, and bridges the small geometry values used by views.
//
// Used by layout code, encoders, and Objective-C callers.
// Uses Foundation value boxes and Swift coding containers.
//
// Main parts, in order: geometry values and their Objective-C bridges.

import Foundation
import CoreGraphics

extension UIEdgeInsets: Equatable, Codable {
    @_transparent public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.top == rhs.top
            && lhs.left == rhs.left
            && lhs.bottom == rhs.bottom
            && lhs.right == rhs.right
    }

    public init(from decoder: any Decoder) throws {
        var values = try decoder.unkeyedContainer()
        self.init(
            top: try values.decode(CGFloat.self),
            left: try values.decode(CGFloat.self),
            bottom: try values.decode(CGFloat.self),
            right: try values.decode(CGFloat.self)
        )
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.unkeyedContainer()
        try values.encode(top)
        try values.encode(left)
        try values.encode(bottom)
        try values.encode(right)
    }
}

extension UIEdgeInsets: _ObjectiveCBridgeable {
    public func _bridgeToObjectiveC() -> NSValue { NSValue(uiEdgeInsets: self) }

    public static func _forceBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) {
        precondition(_conditionallyBridgeFromObjectiveC(source, result: &result))
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) -> Bool {
        guard String(cString: source.objCType) == "{UIEdgeInsets=dddd}" else {
            result = nil
            return false
        }
        result = source.uiEdgeInsetsValue
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: NSValue?) -> Self {
        guard let source else { return .zero }
        var result: Self?
        _forceBridgeFromObjectiveC(source, result: &result)
        return result!
    }
}

extension NSDirectionalEdgeInsets: Equatable, Codable {
    @_transparent public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.top == rhs.top
            && lhs.leading == rhs.leading
            && lhs.bottom == rhs.bottom
            && lhs.trailing == rhs.trailing
    }

    public init(from decoder: any Decoder) throws {
        var values = try decoder.unkeyedContainer()
        self.init(
            top: try values.decode(CGFloat.self),
            leading: try values.decode(CGFloat.self),
            bottom: try values.decode(CGFloat.self),
            trailing: try values.decode(CGFloat.self)
        )
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.unkeyedContainer()
        try values.encode(top)
        try values.encode(leading)
        try values.encode(bottom)
        try values.encode(trailing)
    }
}

extension NSDirectionalEdgeInsets: _ObjectiveCBridgeable {
    public func _bridgeToObjectiveC() -> NSValue { NSValue(directionalEdgeInsets: self) }

    public static func _forceBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) {
        precondition(_conditionallyBridgeFromObjectiveC(source, result: &result))
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) -> Bool {
        guard String(cString: source.objCType) == "{NSDirectionalEdgeInsets=dddd}" else {
            result = nil
            return false
        }
        result = source.directionalEdgeInsetsValue
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: NSValue?) -> Self {
        guard let source else { return .zero }
        var result: Self?
        _forceBridgeFromObjectiveC(source, result: &result)
        return result!
    }
}

extension UIOffset: Equatable, Codable {
    @_transparent public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.horizontal == rhs.horizontal
            && lhs.vertical == rhs.vertical
    }

    public init(from decoder: any Decoder) throws {
        var values = try decoder.unkeyedContainer()
        self.init(
            horizontal: try values.decode(CGFloat.self),
            vertical: try values.decode(CGFloat.self)
        )
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.unkeyedContainer()
        try values.encode(horizontal)
        try values.encode(vertical)
    }
}

extension UIOffset: _ObjectiveCBridgeable {
    public func _bridgeToObjectiveC() -> NSValue { NSValue(uiOffset: self) }

    public static func _forceBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) {
        precondition(_conditionallyBridgeFromObjectiveC(source, result: &result))
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: NSValue, result: inout Self?) -> Bool {
        guard String(cString: source.objCType) == "{UIOffset=dd}" else {
            result = nil
            return false
        }
        result = source.uiOffsetValue
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: NSValue?) -> Self {
        guard let source else { return .zero }
        var result: Self?
        _forceBridgeFromObjectiveC(source, result: &result)
        return result!
    }
}

extension UIFloatRange: Equatable, Codable {
    @_transparent public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.minimum == rhs.minimum
            && lhs.maximum == rhs.maximum
    }

    public init(from decoder: any Decoder) throws {
        var values = try decoder.unkeyedContainer()
        self.init(
            minimum: try values.decode(CGFloat.self),
            maximum: try values.decode(CGFloat.self)
        )
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.unkeyedContainer()
        try values.encode(minimum)
        try values.encode(maximum)
    }
}

@available(swift, deprecated: 4.2, message: "Use == instead.")
public func UIEdgeInsetsEqualToEdgeInsets(_ insets1: UIEdgeInsets, _ insets2: UIEdgeInsets) -> Bool {
    insets1 == insets2
}

@available(swift, deprecated: 4.2, message: "Use == instead.")
public func UIOffsetEqualToOffset(_ offset1: UIOffset, _ offset2: UIOffset) -> Bool {
    offset1 == offset2
}

@available(swift, deprecated: 4.2, message: "Use == instead.")
public func UIFloatRangeIsEqualToRange(_ range: UIFloatRange, _ otherRange: UIFloatRange) -> Bool {
    range == otherRange
}


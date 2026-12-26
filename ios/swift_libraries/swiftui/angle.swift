// Angles, and calculating with values that can move.
//
// Used by effects, shapes, gradients and gestures. Uses the numbers of `animatable_values.swift`.
//
// Main parts, in order: `_VectorMath`, which lends such values the usual signs, and `Angle`.

public protocol _VectorMath: Animatable {}

extension _VectorMath {
    @inlinable
    public var magnitude: Double { return animatableData.magnitudeSquared.squareRoot() }
    @inlinable
    public mutating func negate() { animatableData = .zero - animatableData }
    @inlinable
    prefix public static func - (value: Self) -> Self {
        var turned = value
        turned.negate()
        return turned
    }
    @inlinable
    public static func += (first: inout Self, second: Self) { first.animatableData += second.animatableData }
    @inlinable
    public static func + (first: Self, second: Self) -> Self {
        var sum = first
        sum += second
        return sum
    }
    @inlinable
    public static func -= (first: inout Self, second: Self) { first.animatableData -= second.animatableData }
    @inlinable
    public static func - (first: Self, second: Self) -> Self {
        var rest = first
        rest -= second
        return rest
    }
    @inlinable
    public static func *= (value: inout Self, factor: Double) { value.animatableData.scale(by: factor) }
    @inlinable
    public static func * (value: Self, factor: Double) -> Self {
        var product = value
        product *= factor
        return product
    }
    @inlinable
    public static func /= (value: inout Self, divisor: Double) { value *= 1 / divisor }
    @inlinable
    public static func / (value: Self, divisor: Double) -> Self {
        var part = value
        part /= divisor
        return part
    }
}

@frozen
public struct Angle {
    public var radians: Double

    @inlinable
    public var degrees: Double {
        get { return radians * (180.0 / .pi) }
        set { radians = newValue * (.pi / 180.0) }
    }

    @inlinable
    public init() { radians = 0 }
    @inlinable
    public init(radians: Double) { self.radians = radians }
    @inlinable
    public init(degrees: Double) { radians = degrees * (.pi / 180.0) }
    @inlinable
    public static func radians(_ radians: Double) -> Angle { return Angle(radians: radians) }
    @inlinable
    public static func degrees(_ degrees: Double) -> Angle { return Angle(degrees: degrees) }
}

extension Angle: Hashable, Comparable, Codable {
    @inlinable
    public static func < (first: Angle, second: Angle) -> Bool { return first.radians < second.radians }
}

extension Angle: Animatable, _VectorMath {
    /// Counted as the numbers of points are, so that a movement ends as finely.
    public var animatableData: Double {
        get { return radians * 128 }
        set { radians = newValue / 128 }
    }
    @inlinable
    public static var zero: Angle { return Angle() }
}

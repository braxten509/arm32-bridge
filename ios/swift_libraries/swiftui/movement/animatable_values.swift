// Values that can be worked out in between two others, one step at a time.
//
// Used by `animation.swift`, and by every view and modifier whose numbers can move.
//
// Main parts, in order: `VectorArithmetic` with the numbers and groups of numbers that have it,
// `Animatable`, and points, sizes and rectangles as such values.

import CoreGraphics

public protocol VectorArithmetic: AdditiveArithmetic {
    mutating func scale(by factor: Double)
    /// How large it is, for telling whether a movement is nearly over.
    var magnitudeSquared: Double { get }
}

extension VectorArithmetic {
    func scaled(by factor: Double) -> Self {
        var scaled = self
        scaled.scale(by: factor)
        return scaled
    }
}

extension Double: VectorArithmetic {
    public mutating func scale(by factor: Double) { self *= factor }
    public var magnitudeSquared: Double { return self * self }
}

extension Float: VectorArithmetic {
    public mutating func scale(by factor: Double) { self *= Float(factor) }
    public var magnitudeSquared: Double { return Double(self * self) }
}

extension CGFloat: VectorArithmetic {
    public mutating func scale(by factor: Double) { self *= CGFloat(factor) }
    public var magnitudeSquared: Double { return Double(self * self) }
}

@frozen
public struct EmptyAnimatableData: VectorArithmetic {
    @inlinable
    public init() {}
    @inlinable
    public static var zero: EmptyAnimatableData { return .init() }
    @inlinable
    public static func += (first: inout EmptyAnimatableData, second: EmptyAnimatableData) {}
    @inlinable
    public static func -= (first: inout EmptyAnimatableData, second: EmptyAnimatableData) {}
    @inlinable
    public static func + (first: EmptyAnimatableData, second: EmptyAnimatableData) -> EmptyAnimatableData {
        return .zero
    }
    @inlinable
    public static func - (first: EmptyAnimatableData, second: EmptyAnimatableData) -> EmptyAnimatableData {
        return .zero
    }
    @inlinable
    public mutating func scale(by factor: Double) {}
    @inlinable
    public var magnitudeSquared: Double { return 0 }
}

@frozen
public struct AnimatablePair<First: VectorArithmetic, Second: VectorArithmetic>: VectorArithmetic {
    public var first: First
    public var second: Second

    @inlinable
    public init(_ first: First, _ second: Second) {
        self.first = first
        self.second = second
    }

    public subscript() -> (First, Second) {
        get { return (first, second) }
        set { (first, second) = newValue }
    }

    public static var zero: AnimatablePair { return .init(.zero, .zero) }
    public static func += (one: inout AnimatablePair, other: AnimatablePair) {
        one.first += other.first
        one.second += other.second
    }
    public static func -= (one: inout AnimatablePair, other: AnimatablePair) {
        one.first -= other.first
        one.second -= other.second
    }
    public static func + (one: AnimatablePair, other: AnimatablePair) -> AnimatablePair {
        return .init(one.first + other.first, one.second + other.second)
    }
    public static func - (one: AnimatablePair, other: AnimatablePair) -> AnimatablePair {
        return .init(one.first - other.first, one.second - other.second)
    }
    public mutating func scale(by factor: Double) {
        first.scale(by: factor)
        second.scale(by: factor)
    }
    public var magnitudeSquared: Double { return first.magnitudeSquared + second.magnitudeSquared }
}

@frozen
public struct AnimatableValues<each Value: VectorArithmetic>: VectorArithmetic {
    public var value: (repeat each Value)

    public init(_ value: repeat each Value) { self.value = (repeat each value) }

    public static var zero: AnimatableValues { return .init(repeat (each Value).zero) }
    public static func + (one: AnimatableValues, other: AnimatableValues) -> AnimatableValues {
        return .init(repeat (each one.value) + (each other.value))
    }
    public static func - (one: AnimatableValues, other: AnimatableValues) -> AnimatableValues {
        return .init(repeat (each one.value) - (each other.value))
    }
    public static func += (one: inout AnimatableValues, other: AnimatableValues) { one = one + other }
    public static func -= (one: inout AnimatableValues, other: AnimatableValues) { one = one - other }
    public mutating func scale(by factor: Double) { self = .init(repeat (each value).scaled(by: factor)) }
    public var magnitudeSquared: Double {
        var sum = 0.0
        for part in repeat each value { sum += part.magnitudeSquared }
        return sum
    }
    public static func == (one: AnimatableValues, other: AnimatableValues) -> Bool {
        for isSame in repeat (each one.value) == (each other.value) {
            if !isSame { return false }
        }
        return true
    }
}

public protocol Animatable {
    associatedtype AnimatableData: VectorArithmetic
    var animatableData: AnimatableData { get set }
    static func _makeAnimatable(value: inout _GraphValue<Self>, inputs: _GraphInputs)
}

extension Animatable {
    public static func _makeAnimatable(value: inout _GraphValue<Self>, inputs: _GraphInputs) {}
}

extension Animatable where Self: VectorArithmetic {
    public var animatableData: Self {
        get { return self }
        set { self = newValue }
    }
}

extension Animatable where AnimatableData == EmptyAnimatableData {
    public var animatableData: EmptyAnimatableData {
        @inlinable
        get { return EmptyAnimatableData() }
        @inlinable
        set {}
    }
    public static func _makeAnimatable(value: inout _GraphValue<Self>, inputs: _GraphInputs) {}
}

extension Double: Animatable {
    public typealias AnimatableData = Double
}

extension CGFloat: Animatable {
    public typealias AnimatableData = CGFloat
}

extension CGPoint: Animatable {
    public var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { return .init(x, y) }
        set { (x, y) = (newValue.first, newValue.second) }
    }
}

extension CGSize: Animatable {
    public var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { return .init(width, height) }
        set { (width, height) = (newValue.first, newValue.second) }
    }
}

extension CGRect: Animatable {
    public var animatableData: AnimatablePair<CGPoint.AnimatableData, CGSize.AnimatableData> {
        get { return .init(origin.animatableData, size.animatableData) }
        set { (origin.animatableData, size.animatableData) = (newValue.first, newValue.second) }
    }
}

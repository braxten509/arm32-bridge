// Carries the rate of change of a value.
//
// Used by scrolling and animation.
// Uses the arithmetic of the value it holds.
//
// Main parts, in order: storage, comparison, animation, and arithmetic.

@frozen
public struct _Velocity<Value: Equatable>: Equatable {
    public var valuePerSecond: Value

    public init(valuePerSecond: Value) { self.valuePerSecond = valuePerSecond }
}

extension _Velocity: Sendable where Value: Sendable {}
extension _Velocity: Hashable where Value: Hashable {}

extension _Velocity: Comparable where Value: Comparable {
    public static func < (first: Self, second: Self) -> Bool {
        return first.valuePerSecond < second.valuePerSecond
    }
}

extension _Velocity: Animatable where Value: Animatable {
    public typealias AnimatableData = Value.AnimatableData

    public var animatableData: AnimatableData {
        get { return valuePerSecond.animatableData }
        set { valuePerSecond.animatableData = newValue }
    }
}

extension _Velocity: AdditiveArithmetic where Value: AdditiveArithmetic {
    public init() { self.init(valuePerSecond: .zero) }
    public static var zero: Self { return Self() }

    public static func + (first: Self, second: Self) -> Self {
        return Self(valuePerSecond: first.valuePerSecond + second.valuePerSecond)
    }

    public static func - (first: Self, second: Self) -> Self {
        return Self(valuePerSecond: first.valuePerSecond - second.valuePerSecond)
    }

    public static func += (first: inout Self, second: Self) {
        first.valuePerSecond += second.valuePerSecond
    }

    public static func -= (first: inout Self, second: Self) {
        first.valuePerSecond -= second.valuePerSecond
    }
}

extension _Velocity: VectorArithmetic where Value: VectorArithmetic {
    public var magnitudeSquared: Double { return valuePerSecond.magnitudeSquared }
    public mutating func scale(by factor: Double) { valuePerSecond.scale(by: factor) }
}

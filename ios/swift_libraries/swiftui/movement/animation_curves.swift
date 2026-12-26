// How far a movement has come after some time: along a drawn curve, or on a spring.
//
// Used by `animation.swift` and by programs that ask for single values.
//
// Main parts, in order: `UnitPoint`, `UnitCurve`, `Spring`, and what springs do to any value.

import CoreGraphics
import Foundation

/// A place in a rectangle whose sides are both 1 long.
@frozen
public struct UnitPoint: Hashable {
    public var x: CGFloat
    public var y: CGFloat

    @inlinable
    public init() { self.init(x: 0, y: 0) }

    @inlinable
    public init(x: CGFloat, y: CGFloat) {
        self.x = x
        self.y = y
    }

    public static let zero = UnitPoint(x: 0, y: 0)
    public static let center = UnitPoint(x: 0.5, y: 0.5)
    public static let leading = UnitPoint(x: 0, y: 0.5)
    public static let trailing = UnitPoint(x: 1, y: 0.5)
    public static let top = UnitPoint(x: 0.5, y: 0)
    public static let bottom = UnitPoint(x: 0.5, y: 1)
    public static let topLeading = UnitPoint(x: 0, y: 0)
    public static let topTrailing = UnitPoint(x: 1, y: 0)
    public static let bottomLeading = UnitPoint(x: 0, y: 1)
    public static let bottomTrailing = UnitPoint(x: 1, y: 1)

    func point(in rectangle: CGRect) -> CGPoint {
        return CGPoint(
            x: rectangle.origin.x + rectangle.size.width * x, y: rectangle.origin.y + rectangle.size.height * y)
    }
}

extension UnitPoint: Animatable {
    /// In hundredths, so that a movement of a whole side counts like one of many points.
    public var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { return .init(x * 128, y * 128) }
        set { (x, y) = (newValue.first / 128, newValue.second / 128) }
    }
}

extension UnitPoint: Codable {
    public init(from decoder: any Decoder) throws {
        var numbers = try decoder.unkeyedContainer()
        self.init(x: try numbers.decode(CGFloat.self), y: try numbers.decode(CGFloat.self))
    }
    public func encode(to encoder: any Encoder) throws {
        var numbers = encoder.unkeyedContainer()
        try numbers.encode(x)
        try numbers.encode(y)
    }
}

public struct UnitCurve: Hashable {
    private enum Kind: Hashable {
        case bezier(UnitPoint, UnitPoint)
        case circularIn
        case circularOut
        case circularInOut
    }

    private let kind: Kind

    public static func bezier(startControlPoint: UnitPoint, endControlPoint: UnitPoint) -> UnitCurve {
        return UnitCurve(kind: .bezier(startControlPoint, endControlPoint))
    }

    private static func bezier(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat) -> UnitCurve {
        return bezier(startControlPoint: UnitPoint(x: x1, y: y1), endControlPoint: UnitPoint(x: x2, y: y2))
    }

    public static let linear = bezier(0, 0, 1, 1)
    public static let easeInOut = bezier(0.42, 0, 0.58, 1)
    public static let easeInEaseOut = easeInOut
    public static let easeIn = bezier(0.42, 0, 1, 1)
    public static let easeOut = bezier(0, 0, 0.58, 1)
    public static let circularEaseIn = UnitCurve(kind: .circularIn)
    public static let circularEaseOut = UnitCurve(kind: .circularOut)
    public static let circularEaseInOut = UnitCurve(kind: .circularInOut)

    /// The curve that undoes this one.
    public var inverse: UnitCurve {
        switch kind {
        case let .bezier(first, second):
            return .bezier(
                startControlPoint: UnitPoint(x: first.y, y: first.x),
                endControlPoint: UnitPoint(x: second.y, y: second.x))
        case .circularIn: return .circularEaseOut
        case .circularOut: return .circularEaseIn
        case .circularInOut: return self
        }
    }

    public func value(at progress: Double) -> Double {
        let time = min(max(progress, 0), 1)
        switch kind {
        case let .bezier(first, second):
            let place = UnitCurve.place(where: time, first.x, second.x)
            return UnitCurve.along(place, Double(first.y), Double(second.y))
        case .circularIn: return 1 - (1 - time * time).squareRoot()
        case .circularOut: return (1 - (1 - time) * (1 - time)).squareRoot()
        case .circularInOut:
            guard time >= 0.5 else { return (1 - (1 - 4 * time * time).squareRoot()) / 2 }
            return ((1 - 4 * (1 - time) * (1 - time)).squareRoot() + 1) / 2
        }
    }

    public func velocity(at progress: Double) -> Double {
        let time = min(max(progress, 0), 1)
        guard case let .bezier(first, second) = kind else {
            let step = 0.0001
            let (before, after) = (max(time - step, 0), min(time + step, 1))
            return (value(at: after) - value(at: before)) / (after - before)
        }
        let place = UnitCurve.place(where: time, first.x, second.x)
        let across = UnitCurve.slope(place, Double(first.x), Double(second.x))
        let up = UnitCurve.slope(place, Double(first.y), Double(second.y))
        return across == 0 ? (up == 0 ? 1 : .infinity) : up / across
    }

    private static func along(_ place: Double, _ first: Double, _ second: Double) -> Double {
        let left = 1 - place
        return 3 * left * left * place * first + 3 * left * place * place * second + place * place * place
    }

    private static func slope(_ place: Double, _ first: Double, _ second: Double) -> Double {
        let left = 1 - place
        return 3 * left * left * first + 6 * left * place * (second - first) + 3 * place * place * (1 - second)
    }

    /// How far along the curve its time is `time`: a few quick steps, or halving where those fail.
    private static func place(where time: Double, _ first: CGFloat, _ second: CGFloat) -> Double {
        let (first, second) = (Double(first), Double(second))
        var place = time
        for _ in 0..<8 {
            let miss = along(place, first, second) - time
            if abs(miss) < 1e-7 { return place }
            let slope = slope(place, first, second)
            if abs(slope) < 1e-6 { break }
            place -= miss / slope
        }
        var (low, high) = (0.0, 1.0)
        place = time
        for _ in 0..<40 {
            let miss = along(place, first, second) - time
            if abs(miss) < 1e-7 { break }
            if miss > 0 { high = place } else { low = place }
            place = (low + high) / 2
        }
        return place
    }
}

/// A weight on a spring, let go away from its resting place.
public struct Spring: Hashable {
    /// How fast it would swing with nothing slowing it, in radians a second.
    private let frequency: Double
    public let mass: Double
    /// 1 comes to rest at once without swinging over; less swings, more creeps.
    public let dampingRatio: Double

    private init(frequency: Double, dampingRatio: Double, mass: Double = 1) {
        self.frequency = frequency
        self.dampingRatio = dampingRatio
        self.mass = mass
    }

    public init(duration: TimeInterval = 0.5, bounce: Double = 0) {
        let ratio = bounce >= 0 ? 1 - min(bounce, 1) : 1 / (1 + max(bounce, -0.9999))
        self.init(response: duration, dampingRatio: ratio)
    }

    public init(response: Double, dampingRatio: Double) {
        self.init(frequency: 2 * .pi / max(response, 0.0001), dampingRatio: dampingRatio)
    }

    public init(mass: Double = 1, stiffness: Double, damping: Double, allowOverDamping: Bool = false) {
        let frequency = (stiffness / mass).squareRoot()
        let ratio = damping / (2 * (stiffness * mass).squareRoot())
        self.init(frequency: frequency, dampingRatio: allowOverDamping ? ratio : min(ratio, 1), mass: mass)
    }

    public init(settlingDuration: TimeInterval, dampingRatio: Double, epsilon: Double = 0.001) {
        // The time to rest goes down as the frequency goes up: look for the one that fits.
        let ratio = min(max(dampingRatio, 0.0001), 1)
        var (low, high) = (0.01, 10_000.0)
        for _ in 0..<60 {
            let middle = (low * high).squareRoot()
            let time = Spring(frequency: middle, dampingRatio: ratio).settlingDuration(target: 1.0, epsilon: epsilon)
            if time > settlingDuration { low = middle } else { high = middle }
        }
        self.init(frequency: (low * high).squareRoot(), dampingRatio: ratio)
    }

    public var response: Double { return 2 * .pi / frequency }
    public var duration: TimeInterval { return response }
    public var stiffness: Double { return frequency * frequency * mass }
    public var damping: Double { return 2 * dampingRatio * frequency * mass }
    public var bounce: Double { return dampingRatio <= 1 ? 1 - dampingRatio : 1 / dampingRatio - 1 }
    public var settlingDuration: TimeInterval { return settlingDuration(target: 1.0, epsilon: 0.001) }

    /// How much of the first distance and of the first speed is left after `time`, and the same for the speed.
    private func left(after time: Double) -> (place: (Double, Double), speed: (Double, Double)) {
        let pull = dampingRatio * frequency
        if dampingRatio < 1 {
            let swing = frequency * (1 - dampingRatio * dampingRatio).squareRoot()
            let (sine, cosine) = (SwiftUI.sine(swing * time), SwiftUI.cosine(swing * time))
            let fade = exponential(-pull * time)
            return (
                (fade * (cosine + pull / swing * sine), fade * sine / swing),
                (-fade * sine * (pull * pull / swing + swing), fade * (cosine - pull / swing * sine))
            )
        }
        if dampingRatio == 1 {
            let fade = exponential(-frequency * time)
            return (
                (fade * (1 + frequency * time), fade * time),
                (-fade * frequency * frequency * time, fade * (1 - frequency * time))
            )
        }
        let spread = frequency * (dampingRatio * dampingRatio - 1).squareRoot()
        let (slow, fast) = (-pull + spread, -pull - spread)
        let (slowly, quickly) = (exponential(slow * time), exponential(fast * time))
        let range = slow - fast
        return (
            ((slow * quickly - fast * slowly) / range, (slowly - quickly) / range),
            (slow * fast * (quickly - slowly) / range, (slow * slowly - fast * quickly) / range)
        )
    }

    public func value<Value: VectorArithmetic>(
        target: Value, initialVelocity: Value = .zero, time: TimeInterval
    ) -> Value {
        let left = left(after: time).place
        return target - target.scaled(by: left.0) + initialVelocity.scaled(by: left.1)
    }

    public func velocity<Value: VectorArithmetic>(
        target: Value, initialVelocity: Value = .zero, time: TimeInterval
    ) -> Value {
        let left = left(after: time).speed
        return initialVelocity.scaled(by: left.1) - target.scaled(by: left.0)
    }

    public func update<Value: VectorArithmetic>(
        value: inout Value, velocity: inout Value, target: Value, deltaTime: TimeInterval
    ) {
        let way = target - value
        let next = self.value(target: way, initialVelocity: velocity, time: deltaTime)
        velocity = self.velocity(target: way, initialVelocity: velocity, time: deltaTime)
        value += next
    }

    public func force<Value: VectorArithmetic>(target: Value, position: Value, velocity: Value) -> Value {
        return (target - position).scaled(by: stiffness) - velocity.scaled(by: damping)
    }

    public func settlingDuration<Value: VectorArithmetic>(
        target: Value, initialVelocity: Value = .zero, epsilon: Double
    ) -> TimeInterval {
        guard dampingRatio > 0 else { return .infinity }
        let start = max(target.magnitudeSquared.squareRoot(), initialVelocity.magnitudeSquared.squareRoot() / frequency)
        guard start > epsilon else { return 0 }
        guard dampingRatio >= 1 else { return -logarithm(epsilon / start) / (dampingRatio * frequency) }
        // Without swinging the way left only shrinks, so halving finds the moment.
        var (low, high) = (0.0, 1.0)
        let isOver = { (time: Double) in
            (self.value(target: target, initialVelocity: initialVelocity, time: time) - target).magnitudeSquared
                <= epsilon * epsilon
        }
        while !isOver(high), high < 10_000 { (low, high) = (high, high * 2) }
        for _ in 0..<40 {
            let middle = (low + high) / 2
            if isOver(middle) { high = middle } else { low = middle }
        }
        return high
    }
}

extension Spring {
    /// The same for a value that is only made of numbers, between two such values.
    private func between<Value: Animatable>(
        _ from: Value, _ to: Value, _ work: (Value.AnimatableData) -> Value.AnimatableData
    ) -> Value {
        var result = to
        result.animatableData = work(to.animatableData - from.animatableData)
        return result
    }

    public func value<Value: Animatable>(
        fromValue: Value, toValue: Value, initialVelocity: Value, time: TimeInterval
    ) -> Value {
        return between(fromValue, toValue) {
            fromValue.animatableData
                + value(target: $0, initialVelocity: initialVelocity.animatableData, time: time)
        }
    }

    public func velocity<Value: Animatable>(
        fromValue: Value, toValue: Value, initialVelocity: Value, time: TimeInterval
    ) -> Value {
        return between(fromValue, toValue) {
            velocity(target: $0, initialVelocity: initialVelocity.animatableData, time: time)
        }
    }

    public func force<Value: Animatable>(
        fromValue: Value, toValue: Value, position: Value, velocity: Value
    ) -> Value {
        return between(fromValue, toValue) {
            force(
                target: $0, position: position.animatableData - fromValue.animatableData,
                velocity: velocity.animatableData)
        }
    }

    public func settlingDuration<Value: Animatable>(
        fromValue: Value, toValue: Value, initialVelocity: Value, epsilon: Double
    ) -> TimeInterval {
        return settlingDuration(
            target: toValue.animatableData - fromValue.animatableData,
            initialVelocity: initialVelocity.animatableData, epsilon: epsilon)
    }
}

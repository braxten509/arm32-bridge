// The ways a change can move from the old look to the new one.
//
// Used by programs through `withAnimation` and `.animation`, and by `movements.swift`, which asks an
// animation for each picture. Uses the curves and springs of `animation_curves.swift`.
//
// Main parts, in order: `CustomAnimation` and what it keeps, `Animation`, the ready-made ones, and
// the ones that change another.

import Foundation

public protocol AnimationStateKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

/// What an animation keeps from one picture to the next.
public struct AnimationState<Value: VectorArithmetic> {
    private var kept: [ObjectIdentifier: Any] = [:]

    public init() {}

    public subscript<Key: AnimationStateKey>(key: Key.Type) -> Key.Value {
        get { return (kept[ObjectIdentifier(key)] as? Kept<Key.Value>)?.value ?? Key.defaultValue }
        set { kept[ObjectIdentifier(key)] = Kept(value: newValue) }
    }
}

public struct AnimationContext<Value: VectorArithmetic> {
    public var state = AnimationState<Value>()
    /// Set by an animation that only creeps on: what waits for its end need not wait longer.
    public var isLogicallyComplete = false
    public internal(set) var environment = EnvironmentValues()

    public func withState<Other: VectorArithmetic>(_ state: AnimationState<Other>) -> AnimationContext<Other> {
        return AnimationContext<Other>(
            state: state, isLogicallyComplete: isLogicallyComplete, environment: environment)
    }
}

@preconcurrency
public protocol CustomAnimation: Hashable {
    /// The part of `value`, the whole way, that is done after `time`; nil once it is over.
    nonisolated func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value?
    nonisolated func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value?
    /// Whether this one takes over the state of `previous`, whose movement it interrupts.
    nonisolated func shouldMerge<Value: VectorArithmetic>(
        previous: Animation, value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Bool
}

extension CustomAnimation {
    public func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? { return nil }

    public func shouldMerge<Value: VectorArithmetic>(
        previous: Animation, value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Bool { return false }
}

@usableFromInline
internal class AnimationBoxBase {
    var base: any CustomAnimation { fatalError("an animation without a kind") }
}

private final class AnimationBox<Base: CustomAnimation>: AnimationBoxBase {
    private let kind: Base
    init(_ kind: Base) { self.kind = kind }
    override var base: any CustomAnimation { return kind }
}

@frozen
public struct Animation: Hashable {
    @usableFromInline
    internal var box: AnimationBoxBase

    public init<Base: CustomAnimation>(_ base: Base) { box = AnimationBox(base) }

    public var base: any CustomAnimation { return box.base }

    public static func == (first: Animation, second: Animation) -> Bool {
        return first.box === second.box || AnyHashable(first.base) == AnyHashable(second.base)
    }
    public func hash(into hasher: inout Hasher) { base.hash(into: &hasher) }

    public func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? { return base.animate(value: value, time: time, context: &context) }

    public func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? { return base.velocity(value: value, time: time, context: context) }

    public func shouldMerge<Value: VectorArithmetic>(
        previous: Animation, value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Bool { return base.shouldMerge(previous: previous, value: value, time: time, context: &context) }
}

extension Animation: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { return "\(base)" }
    public var debugDescription: String { return "Animation(\(base))" }
    public var customMirror: Mirror { return Mirror(self, children: ["base": base]) }
}

// MARK: The ready-made ones

private struct CurveAnimation: CustomAnimation {
    let curve: UnitCurve
    let duration: TimeInterval

    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? { return time >= duration ? nil : value.scaled(by: curve.value(at: time / duration)) }

    func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? {
        return time >= duration ? nil : value.scaled(by: curve.velocity(at: time / duration) / duration)
    }
}

/// The place and speed a spring had when it was given a new end.
private struct SpringStart<Value: VectorArithmetic>: AnimationStateKey {
    static var defaultValue: SpringStart? { return nil }
    var time: TimeInterval
    var place: Value
    var speed: Value
}

private struct SpringAnimation: CustomAnimation {
    let spring: Spring
    /// Whether a new end bends the running movement instead of adding a second one.
    let isKeepingSpeed: Bool
    let firstSpeed: Double

    private func start<Value: VectorArithmetic>(_ value: Value, _ state: AnimationState<Value>) -> SpringStart<Value> {
        return state[SpringStart<Value>.self]
            ?? SpringStart(time: 0, place: .zero, speed: value.scaled(by: firstSpeed))
    }

    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? {
        let start = start(value, context.state)
        let (way, passed) = (value - start.place, time - start.time)
        if passed >= spring.duration { context.isLogicallyComplete = true }
        guard passed < spring.settlingDuration(target: way, initialVelocity: start.speed, epsilon: 0.001) else {
            return nil
        }
        return start.place + spring.value(target: way, initialVelocity: start.speed, time: passed)
    }

    func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? {
        let start = start(value, context.state)
        return spring.velocity(
            target: value - start.place, initialVelocity: start.speed, time: time - start.time)
    }

    func shouldMerge<Value: VectorArithmetic>(
        previous: Animation, value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Bool {
        guard isKeepingSpeed, let before = previous.base as? SpringAnimation, before.isKeepingSpeed else {
            return false
        }
        var copy = context
        let place = before.animate(value: value, time: time, context: &copy) ?? value
        let speed = before.velocity(value: value, time: time, context: context) ?? .zero
        context.state[SpringStart<Value>.self] = SpringStart(time: time, place: place, speed: speed)
        context.isLogicallyComplete = false
        return true
    }
}

extension Animation {
    public static let `default` = spring(response: 0.55, dampingFraction: 1)

    private static func curve(_ curve: UnitCurve, _ duration: TimeInterval) -> Animation {
        return Animation(CurveAnimation(curve: curve, duration: duration))
    }

    public static func timingCurve(_ curve: UnitCurve, duration: TimeInterval) -> Animation {
        return .curve(curve, duration)
    }
    public static func timingCurve(
        _ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, duration: TimeInterval = 0.35
    ) -> Animation {
        let first = UnitPoint(x: CGFloat(x1), y: CGFloat(y1))
        let second = UnitPoint(x: CGFloat(x2), y: CGFloat(y2))
        return .curve(.bezier(startControlPoint: first, endControlPoint: second), duration)
    }
    public static func linear(duration: TimeInterval) -> Animation { return .curve(.linear, duration) }
    public static func easeIn(duration: TimeInterval) -> Animation { return .curve(.easeIn, duration) }
    public static func easeOut(duration: TimeInterval) -> Animation { return .curve(.easeOut, duration) }
    public static func easeInOut(duration: TimeInterval) -> Animation { return .curve(.easeInOut, duration) }
    public static var linear: Animation { return linear(duration: 0.35) }
    public static var easeIn: Animation { return easeIn(duration: 0.35) }
    public static var easeOut: Animation { return easeOut(duration: 0.35) }
    public static var easeInOut: Animation { return easeInOut(duration: 0.35) }

    public static func spring(_ spring: Spring, blendDuration: TimeInterval = 0) -> Animation {
        return Animation(SpringAnimation(spring: spring, isKeepingSpeed: true, firstSpeed: 0))
    }
    public static func spring(
        response: Double = 0.5, dampingFraction: Double = 0.825, blendDuration: TimeInterval = 0
    ) -> Animation { return spring(Spring(response: response, dampingRatio: dampingFraction)) }
    public static func spring(
        duration: TimeInterval = 0.5, bounce: Double = 0, blendDuration: Double = 0
    ) -> Animation { return spring(Spring(duration: duration, bounce: bounce)) }
    public static func interactiveSpring(
        response: Double = 0.15, dampingFraction: Double = 0.86, blendDuration: TimeInterval = 0.25
    ) -> Animation { return spring(Spring(response: response, dampingRatio: dampingFraction)) }
    public static func interpolatingSpring(
        mass: Double = 1, stiffness: Double, damping: Double, initialVelocity: Double = 0
    ) -> Animation {
        let spring = Spring(mass: mass, stiffness: stiffness, damping: damping, allowOverDamping: true)
        return interpolatingSpring(spring, initialVelocity: initialVelocity)
    }
    public static func interpolatingSpring(_ spring: Spring, initialVelocity: Double = 0) -> Animation {
        return Animation(SpringAnimation(spring: spring, isKeepingSpeed: false, firstSpeed: initialVelocity))
    }
}

// MARK: Those that change another

private struct DelayedAnimation: CustomAnimation {
    let animation: Animation
    let delay: TimeInterval
    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? {
        return time < delay ? .zero : animation.animate(value: value, time: time - delay, context: &context)
    }
    func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? {
        return time < delay ? .zero : animation.velocity(value: value, time: time - delay, context: context)
    }
}

private struct SpedAnimation: CustomAnimation {
    let animation: Animation
    let speed: Double
    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? { return animation.animate(value: value, time: time * speed, context: &context) }
    func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? { return animation.velocity(value: value, time: time * speed, context: context)?.scaled(by: speed) }
}

/// When the round now running began, and how many are done.
private struct RoundKey: AnimationStateKey {
    static var defaultValue: (start: TimeInterval, count: Int, length: TimeInterval?) { return (0, 0, nil) }
}

private struct RepeatedAnimation: CustomAnimation {
    let animation: Animation
    /// nil goes on forever.
    let count: Int?
    let isGoingBack: Bool

    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? {
        var round = context.state[RoundKey.self]
        let length = round.length ?? RepeatedAnimation.length(of: animation, value, context)
        guard length > 0 else { return nil }
        while time - round.start >= length {
            round.start += length
            round.count += 1
        }
        round.length = length
        context.state[RoundKey.self] = round
        if let count, round.count >= count { return nil }
        let isBack = isGoingBack && round.count % 2 == 1
        let passed = time - round.start
        var inner = AnimationContext<Value>(environment: context.environment)
        return animation.animate(value: value, time: isBack ? length - passed : passed, context: &inner) ?? value
    }

    /// How long one round takes, found by asking until it is over.
    private static func length<Value: VectorArithmetic>(
        of animation: Animation, _ value: Value, _ context: AnimationContext<Value>
    ) -> TimeInterval {
        let isOver = { (time: TimeInterval) -> Bool in
            var inner = AnimationContext<Value>(environment: context.environment)
            return animation.animate(value: value, time: time, context: &inner) == nil
        }
        var (low, high) = (0.0, 0.25)
        while !isOver(high), high < 3600 { (low, high) = (high, high * 2) }
        for _ in 0..<24 {
            let middle = (low + high) / 2
            if isOver(middle) { high = middle } else { low = middle }
        }
        return high
    }
}

private struct SoonCompleteAnimation: CustomAnimation {
    let animation: Animation
    let duration: TimeInterval
    func animate<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: inout AnimationContext<Value>
    ) -> Value? {
        let place = animation.animate(value: value, time: time, context: &context)
        context.isLogicallyComplete = time >= duration
        return place
    }
    func velocity<Value: VectorArithmetic>(
        value: Value, time: TimeInterval, context: AnimationContext<Value>
    ) -> Value? { return animation.velocity(value: value, time: time, context: context) }
}

extension Animation {
    /// Whether it goes on until something else takes its place.
    var isEndless: Bool {
        switch base {
        case let repeated as RepeatedAnimation: return repeated.count == nil
        case let delayed as DelayedAnimation: return delayed.animation.isEndless
        case let sped as SpedAnimation: return sped.animation.isEndless
        default: return false
        }
    }

    public func delay(_ delay: TimeInterval) -> Animation {
        return Animation(DelayedAnimation(animation: self, delay: delay))
    }
    public func speed(_ speed: Double) -> Animation {
        return Animation(SpedAnimation(animation: self, speed: speed))
    }
    public func repeatCount(_ repeatCount: Int, autoreverses: Bool = true) -> Animation {
        return Animation(RepeatedAnimation(animation: self, count: repeatCount, isGoingBack: autoreverses))
    }
    public func repeatForever(autoreverses: Bool = true) -> Animation {
        return Animation(RepeatedAnimation(animation: self, count: nil, isGoingBack: autoreverses))
    }
    public func logicallyComplete(after duration: TimeInterval) -> Animation {
        return Animation(SoonCompleteAnimation(animation: self, duration: duration))
    }
}

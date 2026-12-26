// Turns keyframe tracks into values at specific times.
//
// Used by timelines and keyframe animators.
// Uses vector arithmetic, timing curves and springs to find intermediate values.
//
// Main parts, in order: track protocols, segments, keyframes, and tracks.

import Foundation

public protocol KeyframeTrackContent<Value> {
    associatedtype Value: Animatable = Body.Value
    associatedtype Body: KeyframeTrackContent
    @KeyframeTrackContentBuilder<Value> var body: Body { get }
    func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>)
}

extension KeyframeTrackContent where Value == Body.Value {
    public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        body._resolve(into: &resolved)
    }
}

public protocol Keyframes<Value> {
    associatedtype Value = Body.Value
    associatedtype Body: Keyframes
    @KeyframesBuilder<Value> var body: Body { get }
    func _resolve(into resolved: inout _ResolvedKeyframes<Value>, initialValue: Value, initialVelocity: Value?)
}

extension Keyframes where Value == Body.Value {
    public func _resolve(into resolved: inout _ResolvedKeyframes<Value>, initialValue: Value, initialVelocity: Value?) {
        body._resolve(into: &resolved, initialValue: initialValue, initialVelocity: initialVelocity)
    }
}

extension Keyframes where Body == Never {
    public var body: Never { fatalError("A keyframe track has no body") }
}

extension Never: Keyframes {
    public typealias Value = Never
    public func _resolve(into resolved: inout _ResolvedKeyframes<Never>, initialValue: Never, initialVelocity: Never?) {
    }
}

public struct _ResolvedKeyframeTrackContent<Value: Animatable> {
    fileprivate var segments: [KeyframeSegment<Value>] = []
}

public struct _ResolvedKeyframes<Value> {
    var tracks: [(duration: TimeInterval, insert: (inout Value, TimeInterval) -> Void)] = []
}

private struct KeyframeSegment<Value: Animatable> {
    enum Curve {
        case linear(UnitCurve)
        case cubic(Value?, Value?)
        case spring(Spring, Value?)
    }

    let target: Value
    let duration: TimeInterval
    let curve: Curve

    func sampler(
        from start: Value, entering: Value.AnimatableData, leaving: Value.AnimatableData?
    ) -> (sample: (Double) -> Value, velocity: Value.AnimatableData) {
        let change = target.animatableData - start.animatableData
        let initial = start.animatableData
        guard duration > 0 else { return ({ _ in target }, .zero) }

        func value(_ data: Value.AnimatableData) -> Value {
            var result = start
            result.animatableData = data
            return result
        }

        switch curve {
        case let .linear(curve):
            return (
                { value(initial + change.scaled(by: curve.value(at: $0 / duration))) },
                change.scaled(by: curve.velocity(at: 1) / duration)
            )
        case let .cubic(startVelocity, endVelocity):
            let startSpeed = startVelocity?.animatableData ?? entering
            let endSpeed = endVelocity?.animatableData ?? leaving ?? .zero
            return (
                { time in
                    let progress = time / duration
                    let square = progress * progress
                    let cube = square * progress
                    let traveled = change.scaled(by: 3 * square - 2 * cube)
                    let startPart = startSpeed.scaled(by: duration * (cube - 2 * square + progress))
                    let endPart = endSpeed.scaled(by: duration * (cube - square))
                    return value(initial + traveled + startPart + endPart)
                }, endSpeed
            )
        case let .spring(spring, startVelocity):
            let velocity = startVelocity?.animatableData ?? entering
            return (
                { time in
                    value(initial + spring.value(target: change, initialVelocity: velocity, time: time))
                }, spring.velocity(target: change, initialVelocity: velocity, time: duration)
            )
        }
    }
}

public struct MoveKeyframe<Value: Animatable>: KeyframeTrackContent {
    private let target: Value
    public init(_ to: Value) { target = to }
    public var body: Self { return self }
    public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        resolved.segments.append(.init(target: target, duration: 0, curve: .linear(.linear)))
    }
}

public struct LinearKeyframe<Value: Animatable>: KeyframeTrackContent {
    private let segment: KeyframeSegment<Value>

    public init(_ to: Value, duration: TimeInterval, timingCurve: UnitCurve = .linear) {
        segment = .init(target: to, duration: max(0, duration), curve: .linear(timingCurve))
    }

    public var body: Self { return self }
    public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        resolved.segments.append(segment)
    }
}

public struct CubicKeyframe<Value: Animatable>: KeyframeTrackContent {
    private let segment: KeyframeSegment<Value>

    public init(_ to: Value, duration: TimeInterval, startVelocity: Value? = nil, endVelocity: Value? = nil) {
        segment = .init(target: to, duration: max(0, duration), curve: .cubic(startVelocity, endVelocity))
    }

    public var body: Self { return self }
    public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        resolved.segments.append(segment)
    }
}

public struct SpringKeyframe<Value: Animatable>: KeyframeTrackContent {
    private let segment: KeyframeSegment<Value>

    public init(_ to: Value, duration: TimeInterval? = nil, spring: Spring = Spring(), startVelocity: Value? = nil) {
        segment = .init(
            target: to, duration: max(0, duration ?? spring.settlingDuration),
            curve: .spring(spring, startVelocity))
    }

    public var body: Self { return self }
    public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        resolved.segments.append(segment)
    }
}

public struct KeyframeTrack<Root, Value, Content>: Keyframes
where Value == Content.Value, Content: KeyframeTrackContent {
    private let keyPath: WritableKeyPath<Root, Value>
    private let content: Content

    public init(_ keyPath: WritableKeyPath<Root, Value>, @KeyframeTrackContentBuilder<Value> content: () -> Content) {
        self.keyPath = keyPath
        self.content = content()
    }

    public init(@KeyframeTrackContentBuilder<Root> content: () -> Content) where Root == Value {
        self.init(\Root.self, content: content)
    }

    public func _resolve(into resolved: inout _ResolvedKeyframes<Root>, initialValue: Root, initialVelocity: Root?) {
        var track = _ResolvedKeyframeTrackContent<Value>()
        content._resolve(into: &track)
        var position = initialValue[keyPath: keyPath]
        var velocity = initialVelocity?[keyPath: keyPath].animatableData ?? .zero
        var end: TimeInterval = 0
        var samples: [(start: TimeInterval, sample: (TimeInterval) -> Value)] = []
        for (index, segment) in track.segments.enumerated() {
            let following = index + 1 < track.segments.count ? track.segments[index + 1] : nil
            let automaticVelocity = following.flatMap { next -> Value.AnimatableData? in
                guard segment.duration > 0, next.duration > 0 else { return nil }
                if case .cubic = next.curve {
                    return (next.target.animatableData - position.animatableData)
                        .scaled(by: 1 / (segment.duration + next.duration))
                }
                return nil
            }
            let sample = segment.sampler(from: position, entering: velocity, leaving: automaticVelocity)
            samples.append((end, sample.sample))
            velocity = sample.velocity
            end += segment.duration
            position = segment.target
        }
        let finalValue = position
        resolved.tracks.append(
            (
                end,
                { root, time in
                    if time < end, let segment = samples.last(where: { $0.start <= time }) {
                        root[keyPath: keyPath] = segment.sample(time - segment.start)
                    } else {
                        root[keyPath: keyPath] = finalValue
                    }
                }
            ))
    }
}

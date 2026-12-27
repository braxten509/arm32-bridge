// Reads taps, holds, and movement from a stream of touches.
//
// Used by gesture modifiers and control views.
// Uses gesture readings and coordinate spaces.
//
// Main parts, in order: taps, long presses, and drags.

import CoreGraphics
import Foundation

func touchDistance(_ first: CGPoint, _ second: CGPoint) -> CGFloat {
    let horizontal = first.x - second.x
    let vertical = first.y - second.y
    return (horizontal * horizontal + vertical * vertical).squareRoot()
}

nonisolated public struct TapGesture: Gesture {
    private var kinds: GestureInputKinds = .all
    public var count: Int
    public typealias Body = Never
    public typealias Value = Void

    nonisolated public init(count: Int = 1) { self.count = count }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Void> {
        return tapReading(count: gesture.value.count, kinds: gesture.value.kinds) { _ in () }
    }
}

nonisolated public struct SpatialTapGesture: Gesture {
    public struct Value: Equatable, @unchecked Sendable {
        public var location: CGPoint
    }

    private var kinds: GestureInputKinds = .all
    public var count: Int
    public var coordinateSpace: CoordinateSpace
    public typealias Body = Never

    @_disfavoredOverload
    nonisolated public init(count: Int = 1, coordinateSpace: CoordinateSpace = .local) {
        self.count = count
        self.coordinateSpace = coordinateSpace
    }

    nonisolated public init(count: Int = 1, coordinateSpace: some CoordinateSpaceProtocol = .local) {
        self.init(count: count, coordinateSpace: coordinateSpace.coordinateSpace)
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        return tapReading(count: value.count, kinds: value.kinds) {
            Value(location: inputs.location($0, value.coordinateSpace))
        }
    }
}

private func tapReading<Value>(count: Int, kinds: GestureInputKinds, value: @escaping (CGPoint) -> Value)
    -> _GestureOutputs<Value>
{
    var start: TouchSample?
    return _GestureOutputs { sample in
        guard kinds.contains(sample.kind) else { return .failed }
        if sample.phase == .began { start = sample }
        guard let start, sample.phase != .cancelled, touchDistance(start.position, sample.position) <= 10 else {
            return .failed
        }
        if sample.time - start.time > 0.5 { return .failed }
        if sample.phase == .ended { return sample.tapCount == max(1, count) ? .ended(value(sample.position)) : .failed }
        return .waiting
    }
}

nonisolated public struct LongPressGesture: Gesture {
    private var kinds: GestureInputKinds = .all
    public var minimumDuration: Double
    public var maximumDistance: CGFloat
    public typealias Body = Never
    public typealias Value = Bool

    nonisolated public init(minimumDuration: Double = 0.5, maximumDistance: CGFloat = 10) {
        self.minimumDuration = minimumDuration
        self.maximumDistance = maximumDistance
    }

    nonisolated public init(minimumDuration: Double = 0.5) {
        self.init(minimumDuration: minimumDuration, maximumDistance: 10)
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Bool> {
        let value = gesture.value
        var start: TouchSample?
        return _GestureOutputs { sample in
            guard value.kinds.contains(sample.kind) else { return .failed }
            if sample.phase == .began { start = sample }
            guard let start, sample.phase != .cancelled,
                touchDistance(start.position, sample.position) <= value.maximumDistance
            else { return .failed }
            if sample.time - start.time >= value.minimumDuration { return .ended(true) }
            if sample.phase == .ended { return .failed }
            return sample.phase == .began ? .changed(true) : .waiting
        }
    }
}

@MainActor @preconcurrency
public struct DragGesture: Gesture {
    public struct Value: Equatable, @unchecked Sendable {
        public var time: Date
        public var location: CGPoint
        public var startLocation: CGPoint
        public var velocity: CGSize

        public var translation: CGSize {
            return CGSize(width: location.x - startLocation.x, height: location.y - startLocation.y)
        }

        public var predictedEndLocation: CGPoint {
            return CGPoint(x: location.x + velocity.width / 4, y: location.y + velocity.height / 4)
        }

        public var predictedEndTranslation: CGSize {
            let end = predictedEndLocation
            return CGSize(width: end.x - startLocation.x, height: end.y - startLocation.y)
        }
    }

    var kinds: GestureInputKinds = .all
    /// The ways a drag may start out in, and how long the finger must rest first.
    var directions = _EventDirections.all
    var holdDuration = 0.0
    public var minimumDistance: CGFloat
    public var coordinateSpace: CoordinateSpace
    public typealias Body = Never

    @_disfavoredOverload
    public init(minimumDistance: CGFloat = 10, coordinateSpace: CoordinateSpace = .local) {
        self.minimumDistance = minimumDistance
        self.coordinateSpace = coordinateSpace
    }

    public init(minimumDistance: CGFloat = 10, coordinateSpace: some CoordinateSpaceProtocol = .local) {
        self.init(minimumDistance: minimumDistance, coordinateSpace: coordinateSpace.coordinateSpace)
    }

    nonisolated public static func _makeGesture(
        gesture: _GraphValue<Self>, inputs: _GestureInputs
    ) -> _GestureOutputs<Value> {
        return onMain {
            let space = gesture.value.coordinateSpace
            let distance = gesture.value.minimumDistance
            let kinds = gesture.value.kinds
            let directions = gesture.value.directions
            let wait = gesture.value.holdDuration
            var start: CGPoint?
            var startTime = 0.0
            var previous: (point: CGPoint, time: TimeInterval)?
            var velocity = CGSize.zero
            var recognized = false
            return _GestureOutputs { sample in
                guard sample.phase != .cancelled, kinds.contains(sample.kind) else { return .failed }
                // A clock sample only matters to a drag that waits for the finger to have rested long enough.
                guard sample.phase != .clock || (wait > 0 && !recognized) else { return .waiting }
                let point = inputs.location(sample.position, space)
                if sample.phase == .began {
                    start = point
                    startTime = sample.time
                    previous = nil
                    recognized = false
                    velocity = .zero
                }
                guard let start else { return .failed }
                if let previous, sample.time > previous.time {
                    let elapsed = CGFloat(sample.time - previous.time)
                    velocity = CGSize(
                        width: (point.x - previous.point.x) / elapsed,
                        height: (point.y - previous.point.y) / elapsed)
                }
                previous = (point, sample.time)
                if !recognized {
                    let moved = touchDistance(start, point)
                    let isHeld = sample.time - startTime >= wait
                    // Moving away before the rest is over is some other gesture's business.
                    if !isHeld && moved > 10 { return .failed }
                    if isHeld && moved >= distance {
                        guard moved == 0 || directions.allows(start, point) else { return .failed }
                        recognized = true
                    }
                }
                guard recognized else { return sample.phase == .ended ? .failed : .waiting }
                let value = Value(time: sample.date, location: point, startLocation: start, velocity: velocity)
                return sample.phase == .ended ? .ended(value) : .changed(value)
            }
        }
    }
}

extension _EventDirections {
    /// Whether a movement between two points goes mostly along one of these ways.
    func allows(_ start: CGPoint, _ end: CGPoint) -> Bool {
        let horizontal = end.x - start.x
        let vertical = end.y - start.y
        if abs(horizontal) > abs(vertical) { return contains(horizontal < 0 ? .left : .right) }
        return contains(vertical < 0 ? .up : .down)
    }
}

extension TapGesture {
    nonisolated public init(count: Int = 1, inputKinds: GestureInputKinds = .all) {
        self.init(count: count)
        kinds = inputKinds
    }
}

extension SpatialTapGesture {
    nonisolated public init(
        count: Int = 1, coordinateSpace: some CoordinateSpaceProtocol = .local, inputKinds: GestureInputKinds = .all
    ) {
        self.init(count: count, coordinateSpace: coordinateSpace.coordinateSpace)
        kinds = inputKinds
    }
}

extension LongPressGesture {
    nonisolated public init(
        minimumDuration: Double = 0.5, maximumDistance: CGFloat = 10, inputKinds: GestureInputKinds = .all
    ) {
        self.init(minimumDuration: minimumDuration, maximumDistance: maximumDistance)
        kinds = inputKinds
    }
}

extension DragGesture {
    public init(
        minimumDistance: CGFloat = 10, coordinateSpace: some CoordinateSpaceProtocol = .local,
        inputKinds: GestureInputKinds = .all
    ) {
        self.init(minimumDistance: minimumDistance, coordinateSpace: coordinateSpace.coordinateSpace)
        kinds = inputKinds
    }
}

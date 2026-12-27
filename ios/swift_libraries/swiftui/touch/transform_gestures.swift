// Measures pinch scale and rotation from two touches.
//
// Used by programs that zoom or turn a view with two fingers.
// Uses the gesture input stream and its coordinate information.
//
// Main parts, in order: two-touch measurement, magnification, and rotation.

import CoreGraphics
import Foundation

private func pairedGesture<Value>(
    inputs: _GestureInputs, threshold: Double, kinds: GestureInputKinds,
    measure: @escaping (CGVector, CGVector) -> Double,
    value: @escaping (Date, Double, Double, UnitPoint, CGPoint) -> Value
) -> _GestureOutputs<Value> {
    var start: (vector: CGVector, anchor: UnitPoint, point: CGPoint)?
    var previous: (amount: Double, time: TimeInterval)?
    var last: Value?
    return _GestureOutputs { sample in
        guard sample.phase != .cancelled, kinds.contains(sample.kind) else { return .failed }
        if sample.phase == .clock { return .waiting }
        if sample.phase == .ended {
            if let last { return .ended(last) }
            return .failed
        }
        guard let separation = sample.separation else { return .waiting }
        if start == nil {
            start = (separation, inputs.anchor(sample.position), inputs.location(sample.position, .local))
        }
        guard let start else { return .waiting }
        let amount = measure(start.vector, separation)
        let neutral = measure(start.vector, start.vector)
        guard last != nil || abs(amount - neutral) >= threshold else { return .waiting }
        let speed = previous.map { sample.time > $0.time ? (amount - $0.amount) / (sample.time - $0.time) : 0 } ?? 0
        previous = (amount, sample.time)
        let current = value(sample.date, amount, speed, start.anchor, start.point)
        last = current
        return .changed(current)
    }
}

nonisolated public struct MagnifyGesture: Gesture {
    public struct Value: Equatable, @unchecked Sendable {
        public var time: Date
        public var magnification: CGFloat
        public var velocity: CGFloat
        public var startAnchor: UnitPoint
        public var startLocation: CGPoint
    }

    public var minimumScaleDelta: CGFloat
    public typealias Body = Never
    public init(minimumScaleDelta: CGFloat = 0.01) { self.minimumScaleDelta = minimumScaleDelta }
    private var inputKinds = GestureInputKinds.all

    public init(minimumScaleDelta: CGFloat = 0.01, inputKinds: GestureInputKinds = .all) {
        self.minimumScaleDelta = minimumScaleDelta
        self.inputKinds = inputKinds
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        return pairedGesture(
            inputs: inputs, threshold: Double(gesture.value.minimumScaleDelta), kinds: gesture.value.inputKinds,
            measure: { initial, now in
                let before = (initial.dx * initial.dx + initial.dy * initial.dy).squareRoot()
                let after = (now.dx * now.dx + now.dy * now.dy).squareRoot()
                return before == 0 ? 1 : Double(after / before)
            },
            value: {
                Value(time: $0, magnification: CGFloat($1), velocity: CGFloat($2), startAnchor: $3, startLocation: $4)
            })
    }
}

nonisolated public struct MagnificationGesture: Gesture {
    public var minimumScaleDelta: CGFloat
    public typealias Body = Never
    public typealias Value = CGFloat
    public init(minimumScaleDelta: CGFloat = 0.01) { self.minimumScaleDelta = minimumScaleDelta }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let modern = MagnifyGesture(minimumScaleDelta: gesture.value.minimumScaleDelta)
        return MagnifyGesture._makeGesture(gesture: _GraphValue(modern), inputs: inputs).mapping { $0.magnification }
    }
}

nonisolated public struct RotateGesture: Gesture {
    public struct Value: Equatable, @unchecked Sendable {
        public var time: Date
        public var rotation: Angle
        public var velocity: Angle
        public var startAnchor: UnitPoint
        public var startLocation: CGPoint
    }

    public var minimumAngleDelta: Angle
    public typealias Body = Never
    public init(minimumAngleDelta: Angle = .degrees(1)) { self.minimumAngleDelta = minimumAngleDelta }
    private var inputKinds = GestureInputKinds.all

    public init(minimumAngleDelta: Angle = .degrees(1), inputKinds: GestureInputKinds = .all) {
        self.minimumAngleDelta = minimumAngleDelta
        self.inputKinds = inputKinds
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        return pairedGesture(
            inputs: inputs, threshold: abs(gesture.value.minimumAngleDelta.radians), kinds: gesture.value.inputKinds,
            measure: { old, now in
                let cross = old.dx * now.dy - old.dy * now.dx
                let dot = old.dx * now.dx + old.dy * now.dy
                return angle(Double(cross), Double(dot))
            },
            value: {
                Value(time: $0, rotation: .radians($1), velocity: .radians($2), startAnchor: $3, startLocation: $4)
            })
    }
}

nonisolated public struct RotationGesture: Gesture {
    public var minimumAngleDelta: Angle
    public typealias Body = Never
    public typealias Value = Angle
    public init(minimumAngleDelta: Angle = .degrees(1)) { self.minimumAngleDelta = minimumAngleDelta }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let modern = RotateGesture(minimumAngleDelta: gesture.value.minimumAngleDelta)
        return RotateGesture._makeGesture(gesture: _GraphValue(modern), inputs: inputs).mapping { $0.rotation }
    }
}

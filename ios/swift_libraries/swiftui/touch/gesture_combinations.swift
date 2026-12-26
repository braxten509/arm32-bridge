// Combines two gestures while preserving the values reported by each.
//
// Used by programs to recognize gestures together, in order, or as alternatives.
// Uses the input stream and readings from gesture_values.swift.
//
// Main parts, in order: simultaneous, exclusive, and sequenced gestures.

@frozen nonisolated public struct SimultaneousGesture<First: Gesture, Second: Gesture>: Gesture {
    @frozen public struct Value {
        public var first: First.Value?
        public var second: Second.Value?
    }

    public var first: First
    public var second: Second
    public typealias Body = Never

    public init(_ first: First, _ second: Second) { (self.first, self.second) = (first, second) }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let first = First._makeGesture(gesture: _GraphValue(gesture.value.first), inputs: inputs)
        let second = Second._makeGesture(gesture: _GraphValue(gesture.value.second), inputs: inputs)
        var value = Value()
        var finishedFirst = false
        var finishedSecond = false
        return _GestureOutputs(
            receive: { sample in
                var changed = false
                if !finishedFirst {
                    switch first.receive(sample) {
                    case let .changed(current): value.first = current; changed = true
                    case let .ended(current): value.first = current; finishedFirst = true; changed = true
                    case .failed: finishedFirst = true
                    case .waiting: break
                    }
                }
                if !finishedSecond {
                    switch second.receive(sample) {
                    case let .changed(current): value.second = current; changed = true
                    case let .ended(current): value.second = current; finishedSecond = true; changed = true
                    case .failed: finishedSecond = true
                    case .waiting: break
                    }
                }
                if finishedFirst && finishedSecond {
                    return value.first == nil && value.second == nil ? .failed : .ended(value)
                }
                return changed ? .changed(value) : .waiting
            },
            reset: {
                first.reset()
                second.reset()
            })
    }
}

extension SimultaneousGesture.Value: Equatable where First.Value: Equatable, Second.Value: Equatable {}
extension SimultaneousGesture.Value: Hashable where First.Value: Hashable, Second.Value: Hashable {}

@frozen nonisolated public struct ExclusiveGesture<First: Gesture, Second: Gesture>: Gesture {
    @frozen public enum Value {
        case first(First.Value)
        case second(Second.Value)
    }

    public var first: First
    public var second: Second
    public typealias Body = Never

    public init(_ first: First, _ second: Second) { (self.first, self.second) = (first, second) }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let first = First._makeGesture(gesture: _GraphValue(gesture.value.first), inputs: inputs)
        let second = Second._makeGesture(gesture: _GraphValue(gesture.value.second), inputs: inputs)
        var useSecond = false
        var buffered: [TouchSample] = []
        return _GestureOutputs(
            receive: { sample in
                if useSecond { return second.receive(sample).map(Value.second) }
                let reading = first.receive(sample)
                switch reading {
                case .waiting:
                    if sample.phase != .clock { buffered.append(sample) }
                case .failed:
                    useSecond = true
                    var output: GestureReading<Second.Value> = .waiting
                    for previous in buffered { output = second.receive(previous) }
                    buffered = []
                    if case .ended = output { return output.map(Value.second) }
                    return second.receive(sample).map(Value.second)
                default:
                    buffered = []
                }
                return reading.map(Value.first)
            },
            reset: {
                first.reset()
                second.reset()
            })
    }
}

extension ExclusiveGesture.Value: Equatable where First.Value: Equatable, Second.Value: Equatable {}

@frozen nonisolated public struct SequenceGesture<First: Gesture, Second: Gesture>: Gesture {
    @frozen public enum Value {
        case first(First.Value)
        case second(First.Value, Second.Value?)
    }

    public var first: First
    public var second: Second
    public typealias Body = Never

    public init(_ first: First, _ second: Second) { (self.first, self.second) = (first, second) }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let first = First._makeGesture(gesture: _GraphValue(gesture.value.first), inputs: inputs)
        let second = Second._makeGesture(gesture: _GraphValue(gesture.value.second), inputs: inputs)
        var finished: First.Value?
        return _GestureOutputs(
            receive: { sample in
                if let finished { return second.receive(sample).map { .second(finished, $0) } }
                let reading = first.receive(sample)
                if case let .ended(value) = reading {
                    finished = value
                    var began = sample
                    began.phase = .began
                    _ = second.receive(began)
                    return .changed(.second(value, nil))
                }
                return reading.map(Value.first)
            },
            reset: {
                first.reset()
                second.reset()
            })
    }
}

extension SequenceGesture.Value: Equatable where First.Value: Equatable, Second.Value: Equatable {}

extension Gesture {
    nonisolated public func simultaneously<Other: Gesture>(with other: Other) -> SimultaneousGesture<Self, Other> {
        return .init(self, other)
    }

    nonisolated public func exclusively<Other: Gesture>(before other: Other) -> ExclusiveGesture<Self, Other> {
        return .init(self, other)
    }

    public func sequenced<Other: Gesture>(before other: Other) -> SequenceGesture<Self, Other> {
        return .init(self, other)
    }
}

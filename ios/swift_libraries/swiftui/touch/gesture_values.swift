// Connects a gesture's input stream to the values a program reads.
//
// Used by the gesture modifiers and by a program's own gestures.
// Uses nodes for state and transactions for changes made during a gesture.
//
// Main parts, in order: events, the gesture protocol, callbacks, and gesture state.

import CoreGraphics
import Foundation

struct TouchSample {
    enum Phase { case began, moved, ended, cancelled, clock }
    var phase: Phase
    var position: CGPoint
    var time: TimeInterval
    var date: Date { return Date(timeIntervalSinceReferenceDate: time) }
    var tapCount: Int
    var kind: GestureInputKinds
    var modifiers: EventModifiers
    var separation: CGVector?
    var contacts: [SpatialEventCollection.Event] = []
}

enum GestureReading<Value> {
    case waiting
    case changed(Value)
    case ended(Value)
    case failed

    func map<Result>(_ convert: (Value) -> Result) -> GestureReading<Result> {
        switch self {
        case .waiting: return .waiting
        case .failed: return .failed
        case let .changed(value): return .changed(convert(value))
        case let .ended(value): return .ended(convert(value))
        }
    }
}

public struct _GestureInputs {
    var location: (CGPoint, CoordinateSpace) -> CGPoint
    var anchor: (CGPoint) -> UnitPoint
    let node: Node
}

public struct _GestureOutputs<Value> {
    let receive: (TouchSample) -> GestureReading<Value>
    var reset: () -> Void = {}

    func mapping<Result>(_ convert: @escaping (Value) -> Result) -> _GestureOutputs<Result> {
        return _GestureOutputs<Result>(receive: { receive($0).map(convert) }, reset: reset)
    }
}

@preconcurrency @MainActor
public protocol Gesture<Value> {
    associatedtype Value
    associatedtype Body: Gesture
    var body: Body { get }
    nonisolated static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value>
}

extension Gesture where Self.Value == Self.Body.Value {
    nonisolated public static func _makeGesture(
        gesture: _GraphValue<Self>, inputs: _GestureInputs
    ) -> _GestureOutputs<Value> {
        return onMain {
            let body = inputs.node.reading { gesture.value.body }
            return Body._makeGesture(gesture: _GraphValue(body), inputs: inputs)
        }
    }
}

extension Gesture where Body == Never {
    public var body: Never { fatalError("This gesture has no body") }
}

extension Never: Gesture {
    nonisolated public static func _makeGesture(
        gesture: _GraphValue<Never>, inputs: _GestureInputs
    ) -> _GestureOutputs<Never> {
        return _GestureOutputs { _ in .failed }
    }
}

extension Optional: Gesture where Wrapped: Gesture {
    public typealias Body = Never

    nonisolated public static func _makeGesture(
        gesture: _GraphValue<Self>, inputs: _GestureInputs
    ) -> _GestureOutputs<Wrapped.Value> {
        guard let wrapped = gesture.value else { return _GestureOutputs { _ in .failed } }
        return Wrapped._makeGesture(gesture: _GraphValue(wrapped), inputs: inputs)
    }
}

@usableFromInline
internal class AnyGestureStorageBase<Value> {
    let build: (_GestureInputs) -> _GestureOutputs<Value>

    init<Source: Gesture>(_ source: Source) where Source.Value == Value {
        build = { Source._makeGesture(gesture: _GraphValue(source), inputs: $0) }
    }
}

@frozen nonisolated public struct AnyGesture<Value>: Gesture {
    private var storage: AnyGestureStorageBase<Value>
    public typealias Body = Never

    nonisolated public init<T>(_ gesture: T) where T: Gesture, T.Value == Value {
        storage = AnyGestureStorageBase(gesture)
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        return gesture.value.storage.build(inputs)
    }
}

nonisolated public struct _MapGesture<Content: Gesture, Value>: Gesture {
    let content: Content
    let convert: (Content.Value) -> Value
    public typealias Body = Never

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        return Content._makeGesture(gesture: _GraphValue(value.content), inputs: inputs).mapping(value.convert)
    }
}

nonisolated public struct _ChangedGesture<Content: Gesture>: Gesture where Content.Value: Equatable {
    let content: Content
    let action: (Content.Value) -> Void
    public typealias Body = Never
    public typealias Value = Content.Value

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        let inner = Content._makeGesture(gesture: _GraphValue(value.content), inputs: inputs)
        var previous: Value?
        return _GestureOutputs(
            receive: { sample in
                let reading = inner.receive(sample)
                if case let .changed(current) = reading, previous != current {
                    previous = current
                    withTransaction(Transaction()) { value.action(current) }
                }
                return reading
            },
            reset: {
                previous = nil
                inner.reset()
            })
    }
}

nonisolated public struct _EndedGesture<Content: Gesture>: Gesture {
    let content: Content
    let action: (Content.Value) -> Void
    public typealias Body = Never
    public typealias Value = Content.Value

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        let inner = Content._makeGesture(gesture: _GraphValue(value.content), inputs: inputs)
        return _GestureOutputs(
            receive: { sample in
                let reading = inner.receive(sample)
                if case let .ended(current) = reading { withTransaction(Transaction()) { value.action(current) } }
                return reading
            }, reset: inner.reset)
    }
}

extension Gesture {
    nonisolated public func map<T>(_ body: @escaping (Value) -> T) -> _MapGesture<Self, T> {
        return _MapGesture(content: self, convert: body)
    }

    nonisolated public func onEnded(_ action: @escaping (Value) -> Void) -> _EndedGesture<Self> {
        return _EndedGesture(content: self, action: action)
    }
}

extension Gesture where Value: Equatable {
    nonisolated public func onChanged(_ action: @escaping (Value) -> Void) -> _ChangedGesture<Self> {
        return _ChangedGesture(content: self, action: action)
    }
}

@propertyWrapper @frozen
public struct GestureState<Value>: DynamicProperty, ConnectedProperty {
    private var state: State<Value>
    fileprivate let reset: (Binding<Value>) -> Void

    public init(wrappedValue: Value) { self.init(wrappedValue: wrappedValue, resetTransaction: Transaction()) }
    public init(initialValue: Value) { self.init(wrappedValue: initialValue) }

    public init(wrappedValue: Value, resetTransaction: Transaction) {
        state = State(wrappedValue: wrappedValue)
        reset = { binding in withTransaction(resetTransaction) { binding.wrappedValue = wrappedValue } }
    }

    public init(initialValue: Value, resetTransaction: Transaction) {
        self.init(wrappedValue: initialValue, resetTransaction: resetTransaction)
    }

    public init(wrappedValue: Value, reset: @escaping (Value, inout Transaction) -> Void) {
        state = State(wrappedValue: wrappedValue)
        self.reset = { binding in
            var transaction = Transaction()
            reset(binding.wrappedValue, &transaction)
            withTransaction(transaction) { binding.wrappedValue = wrappedValue }
        }
    }

    public init(initialValue: Value, reset: @escaping (Value, inout Transaction) -> Void) {
        self.init(wrappedValue: initialValue, reset: reset)
    }

    public var wrappedValue: Value { return state.wrappedValue }
    public var projectedValue: Self { return self }
    fileprivate var binding: Binding<Value> { return state.projectedValue }
    mutating func connect(_ node: Node, _ place: Int) { state.connect(node, place) }
}

extension GestureState where Value: ExpressibleByNilLiteral {
    public init() { self.init(wrappedValue: nil) }
    public init(resetTransaction: Transaction) { self.init(wrappedValue: nil, resetTransaction: resetTransaction) }
    public init(reset: @escaping (Value, inout Transaction) -> Void) { self.init(wrappedValue: nil, reset: reset) }
}

@frozen nonisolated public struct GestureStateGesture<Base: Gesture, State>: Gesture {
    public typealias Body = Never
    public typealias Value = Base.Value

    public var base: Base
    public var state: GestureState<State>
    public var body: (Value, inout State, inout Transaction) -> Void

    public init(base: Base, state: GestureState<State>, body: @escaping (Value, inout State, inout Transaction) -> Void)
    {
        self.base = base
        self.state = state
        self.body = body
    }

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        let inner = Base._makeGesture(gesture: _GraphValue(value.base), inputs: inputs)
        var updated = false
        return _GestureOutputs(
            receive: { sample in
                let reading = inner.receive(sample)
                if case let .changed(current) = reading {
                    let binding = value.state.binding
                    var state = binding.wrappedValue
                    var transaction = Transaction()
                    value.body(current, &state, &transaction)
                    withTransaction(transaction) { binding.wrappedValue = state }
                    updated = true
                }
                return reading
            },
            reset: {
                inner.reset()
                if updated { value.state.reset(value.state.binding) }
                updated = false
            })
    }
}

extension Gesture {
    public func updating<State>(
        _ state: GestureState<State>, body: @escaping (Value, inout State, inout Transaction) -> Void
    ) -> GestureStateGesture<Self, State> {
        return .init(base: self, state: state, body: body)
    }
}

// What a view keeps and watches: `State`, `Binding`, models, and the settings around it.
//
// Used by programs' views and by `views.swift`, which connects a view's properties before its
// body runs. Uses the runtime's own list of a type's fields, `Node` and Combine.
//
// Main parts, in order: finding a view's properties, places values are kept, `State` and its
// lazy kin, `Binding`, the three wrappers for models, and `Environment`.

import Combine
import Observation
import os

public protocol DynamicProperty {
    static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs)
    static var _propertyBehaviors: UInt32 { get }
    static var _propertyStorageSize: Int? { get }
    mutating func update()
}

extension DynamicProperty {
    public static func _makeProperty<Container>(
        in buffer: inout _DynamicPropertyBuffer, container: _GraphValue<Container>, fieldOffset: Int,
        inputs: inout _GraphInputs
    ) {}
    public static var _propertyBehaviors: UInt32 { return 0 }
    public static var _propertyStorageSize: Int? { return nil }
    public mutating func update() {}
}

/// One of ours, which finds its kept part in the node by its place in the view.
protocol ConnectedProperty: DynamicProperty {
    mutating func connect(_ node: Node, _ place: Int)
}

private struct FieldDescription {
    var name: UnsafePointer<CChar>?
    var release: (@convention(c) (UnsafePointer<CChar>?) -> Void)?
    var isStrong = false
    var isVariable = false
}

@_silgen_name("swift_reflectionMirror_recursiveCount")
private func fieldCount(_ type: Any.Type) -> Int
@_silgen_name("swift_reflectionMirror_recursiveChildMetadata")
private func fieldType(_ type: Any.Type, index: Int, field: UnsafeMutablePointer<FieldDescription>) -> Any.Type
@_silgen_name("swift_reflectionMirror_recursiveChildOffset")
private func fieldOffset(_ type: Any.Type, index: Int) -> Int

private var knownFields: [ObjectIdentifier: [(offset: Int, type: Any.Type)]] = [:]

/// Where the parts of a struct or tuple lie, and their types.
func fields(of type: Any.Type) -> [(offset: Int, type: Any.Type)] {
    if let known = knownFields[ObjectIdentifier(type)] { return known }
    let found = (0..<fieldCount(type)).map { index -> (offset: Int, type: Any.Type) in
        var field = FieldDescription()
        let part = fieldType(type, index: index, field: &field)
        field.release?(field.name)
        return (fieldOffset(type, index: index), part)
    }
    knownFields[ObjectIdentifier(type)] = found
    return found
}

/// Connects every property in `value` to what `node` keeps for it.
func connectProperties<Value>(of value: inout Value, to node: Node) {
    withUnsafeMutablePointer(to: &value) {
        connectProperties(at: UnsafeMutableRawPointer($0), of: Value.self, to: node, place: 0)
    }
}

private func connectProperties(at address: UnsafeMutableRawPointer, of type: Any.Type, to node: Node, place: Int) {
    for (offset, part) in fields(of: type) {
        guard let part = part as? any DynamicProperty.Type else { continue }
        connect(part, at: address + offset, to: node, place: place + offset)
    }
}

private func connect<Property: DynamicProperty>(
    _ type: Property.Type, at address: UnsafeMutableRawPointer, to node: Node, place: Int
) {
    let property = address.assumingMemoryBound(to: Property.self)
    if var connected = property.pointee as? any ConnectedProperty {
        connected.connect(node, place)
        property.pointee = connected as! Property
    } else {
        connectProperties(at: address, of: type, to: node, place: place)
        property.pointee.update()
    }
}

open class AnyLocationBase {
    init() {}
}

/// Where a value is kept; views that read it are made again when it changes.
open class AnyLocation<Value>: AnyLocationBase {
    func read() -> Value { fatalError("a place without a value") }
    func write(_ value: Value, _ transaction: Transaction) {}
    /// Notes that `node` depends on the value.
    func watch(_ node: Node) {}
}

final class KeptValue<Value>: AnyLocation<Value> {
    private var value: Value
    private var readers: [ObjectIdentifier: WeakNode] = [:]

    init(_ value: Value) { self.value = value }

    override func read() -> Value {
        if let node = Node.current { watch(node) }
        return value
    }

    override func write(_ value: Value, _ transaction: Transaction) {
        guard !isSame(self.value, value) else {
            self.value = value
            return
        }
        let told = readers
        readers = [:]
        transaction.run { told.values.forEach { $0.node?.becomeStale() } }
        self.value = value
    }

    override func watch(_ node: Node) { readers[ObjectIdentifier(node)] = WeakNode(node: node) }

    /// The value without noting who asked.
    var quietly: Value { return value }
}

struct WeakNode {
    weak var node: Node?
}

private final class FixedValue<Value>: AnyLocation<Value> {
    private let value: Value
    init(_ value: Value) { self.value = value }
    override func read() -> Value { return value }
}

private final class AskedValue<Value>: AnyLocation<Value> {
    private let get: () -> Value
    private let set: (Value, Transaction) -> Void
    init(_ get: @escaping () -> Value, _ set: @escaping (Value, Transaction) -> Void) {
        self.get = get
        self.set = set
    }
    override func read() -> Value { return get() }
    override func write(_ value: Value, _ transaction: Transaction) { transaction.run { set(value, transaction) } }
}

private final class PartOfValue<Whole, Part>: AnyLocation<Part> {
    private let whole: AnyLocation<Whole>
    private let path: WritableKeyPath<Whole, Part>
    init(_ whole: AnyLocation<Whole>, _ path: WritableKeyPath<Whole, Part>) {
        self.whole = whole
        self.path = path
    }
    override func read() -> Part { return whole.read()[keyPath: path] }
    override func write(_ value: Part, _ transaction: Transaction) {
        var changed = whole.read()
        changed[keyPath: path] = value
        whole.write(changed, transaction)
    }
    override func watch(_ node: Node) { whole.watch(node) }
}

@frozen
@propertyWrapper
public struct State<Value>: DynamicProperty, ConnectedProperty {
    @usableFromInline
    internal var _value: Value
    @usableFromInline
    internal var _location: AnyLocation<Value>?

    public init(wrappedValue value: Value) { _value = value }

    /// Newer programs watch an object without its telling them; it is made each time, and only the first is kept.
    @usableFromInline
    internal init(wrappedValue thunk: @autoclosure @escaping () -> Value) where Value: AnyObject, Value: Observable {
        _value = thunk()
    }

    public init(initialValue value: Value) { _value = value }

    public var wrappedValue: Value {
        get { return _location?.read() ?? _value }
        nonmutating set { _location?.write(newValue, .now) }
    }

    public var projectedValue: Binding<Value> {
        let location = _location ?? FixedValue(_value)
        return Binding(location: location, value: (location as? KeptValue)?.quietly ?? _value)
    }

    mutating func connect(_ node: Node, _ place: Int) {
        let kept = node.kept[place] as? KeptValue<Value> ?? KeptValue(_value)
        node.kept[place] = kept
        _location = kept
    }
}

extension State where Value: ExpressibleByNilLiteral {
    @inlinable
    public init() { self.init(wrappedValue: nil) }
}

/// The `State` of newer programs, which makes its first value only when it is needed.
@frozen
@propertyWrapper
public struct LazyState<Value>: DynamicProperty, ConnectedProperty {
    public enum Storage {
        case thunk(() -> Value)
        case value(Value)
    }

    internal var _storage: Storage
    internal var _location: AnyLocation<Value>?

    public init(wrappedValue thunk: @autoclosure @escaping () -> Value) { _storage = .thunk(thunk) }
    public init() where Value: ExpressibleByNilLiteral { _storage = .value(nil) }

    private var first: Value {
        switch _storage {
        case let .thunk(make): return make()
        case let .value(value): return value
        }
    }

    public var wrappedValue: Value {
        get { return _location?.read() ?? first }
        nonmutating set { _location?.write(newValue, .now) }
    }

    public var projectedValue: Binding<Value> {
        let location = _location ?? FixedValue(first)
        return Binding(location: location, value: (location as? KeptValue)?.quietly ?? location.read())
    }

    mutating func connect(_ node: Node, _ place: Int) {
        let kept = node.kept[place] as? KeptValue<Value> ?? KeptValue(first)
        node.kept[place] = kept
        _location = kept
    }
}

@frozen
@propertyWrapper
@dynamicMemberLookup
public struct Binding<Value> {
    public var transaction: Transaction
    package var location: AnyLocation<Value>
    package var _value: Value

    init(location: AnyLocation<Value>, value: Value) {
        transaction = Transaction()
        self.location = location
        _value = value
    }

    @preconcurrency
    public init(
        get: @escaping @isolated(any) @Sendable () -> Value, set: @escaping @isolated(any) @Sendable (Value) -> Void
    ) {
        let get = unsafeBitCast(get, to: (() -> Value).self)
        let set = unsafeBitCast(set, to: ((Value) -> Void).self)
        self.init(location: AskedValue(get) { value, _ in set(value) }, value: get())
    }

    @preconcurrency
    public init(
        get: @escaping @isolated(any) @Sendable () -> Value,
        set: @escaping @isolated(any) @Sendable (Value, Transaction) -> Void
    ) {
        let get = unsafeBitCast(get, to: (() -> Value).self)
        let set = unsafeBitCast(set, to: ((Value, Transaction) -> Void).self)
        self.init(location: AskedValue(get, set), value: get())
    }

    public static func constant(_ value: Value) -> Binding<Value> {
        return Binding(location: FixedValue(value), value: value)
    }

    public var wrappedValue: Value {
        get { return location.read() }
        nonmutating set { location.write(newValue, Transaction.now.merging(transaction)) }
    }

    public var projectedValue: Binding<Value> { return self }

    public func transaction(_ transaction: Transaction) -> Binding<Value> {
        var changed = self
        changed.transaction = transaction
        return changed
    }
    public func animation(_ animation: Animation? = .default) -> Binding<Value> {
        var changed = self
        changed.transaction.animation = animation
        return changed
    }

    public subscript<Subject>(dynamicMember path: WritableKeyPath<Value, Subject>) -> Binding<Subject> {
        var part = Binding<Subject>(location: PartOfValue(location, path), value: _value[keyPath: path])
        part.transaction = transaction
        return part
    }
}

extension Binding: DynamicProperty, ConnectedProperty {
    mutating func connect(_ node: Node, _ place: Int) { location.watch(node) }
}

/// Makes `node` stale whenever `model` says it will change.
func watch<Model: ObservableObject>(_ model: Model, for node: Node, _ place: Int) {
    let known = node.kept[place] as? (ObjectIdentifier, AnyCancellable)
    guard known?.0 != ObjectIdentifier(model) else { return }
    let watching = model.objectWillChange.sink { [weak node] _ in node?.becomeStale() }
    node.kept[place] = (ObjectIdentifier(model), watching)
}

/// A binding to a model's own property.
func binding<Model: AnyObject, Subject>(
    _ model: Model, _ path: ReferenceWritableKeyPath<Model, Subject>
) -> Binding<Subject> {
    return Binding(location: PartOfModel(model, path), value: model[keyPath: path])
}

private final class PartOfModel<Model: AnyObject, Part>: AnyLocation<Part> {
    private let model: Model
    private let path: ReferenceWritableKeyPath<Model, Part>
    init(_ model: Model, _ path: ReferenceWritableKeyPath<Model, Part>) {
        self.model = model
        self.path = path
    }
    override func read() -> Part { return model[keyPath: path] }
    override func write(_ value: Part, _ transaction: Transaction) {
        transaction.run { model[keyPath: path] = value }
    }
}

@propertyWrapper
@preconcurrency
@MainActor
@frozen
public struct ObservedObject<ObjectType: ObservableObject>: DynamicProperty, @preconcurrency ConnectedProperty {
    @dynamicMemberLookup
    @preconcurrency
    @MainActor
    @frozen
    public struct Wrapper {
        internal let root: ObjectType
        public subscript<Subject>(
            dynamicMember path: ReferenceWritableKeyPath<ObjectType, Subject>
        ) -> Binding<Subject> { return binding(root, path) }
    }

    @usableFromInline
    internal var _seed: Int = 0
    public var wrappedValue: ObjectType

    public init(wrappedValue: ObjectType) { self.wrappedValue = wrappedValue }

    public var projectedValue: Wrapper { return Wrapper(root: wrappedValue) }

    mutating func connect(_ node: Node, _ place: Int) { watch(wrappedValue, for: node, place) }
}

@frozen
@propertyWrapper
@preconcurrency
@MainActor
public struct StateObject<ObjectType: ObservableObject>: DynamicProperty, @preconcurrency ConnectedProperty {
    @usableFromInline
    @frozen
    internal enum Storage {
        case initially(() -> ObjectType)
        case object(ObservedObject<ObjectType>)
    }

    @usableFromInline
    internal var storage: Storage

    @inlinable
    nonisolated public init(wrappedValue thunk: @autoclosure @escaping () -> ObjectType) {
        storage = .initially(thunk)
    }

    public var wrappedValue: ObjectType {
        switch storage {
        case let .initially(make): return make()
        case let .object(watched): return watched.wrappedValue
        }
    }

    public var projectedValue: ObservedObject<ObjectType>.Wrapper { return .init(root: wrappedValue) }

    mutating func connect(_ node: Node, _ place: Int) {
        let model = node.kept["model \(place)"] as? ObjectType ?? wrappedValue
        node.kept["model \(place)"] = model
        storage = .object(ObservedObject(wrappedValue: model))
        watch(model, for: node, place)
    }
}

@frozen
@propertyWrapper
@preconcurrency
@MainActor
public struct EnvironmentObject<ObjectType: ObservableObject>: DynamicProperty, @preconcurrency ConnectedProperty {
    @dynamicMemberLookup
    @frozen
    @preconcurrency
    @MainActor
    public struct Wrapper {
        internal let root: ObjectType
        public subscript<Subject>(
            dynamicMember path: ReferenceWritableKeyPath<ObjectType, Subject>
        ) -> Binding<Subject> { return binding(root, path) }
    }

    @usableFromInline
    nonisolated(unsafe) package var _store: ObjectType?
    @usableFromInline
    internal var _seed: Int = 0

    @inlinable
    public var wrappedValue: ObjectType {
        guard let store = _store else { error() }
        return store
    }

    public var projectedValue: Wrapper { return Wrapper(root: wrappedValue) }

    @usableFromInline
    internal func error() -> Never {
        fatalError("No ObservableObject of type \(ObjectType.self) found.")
    }

    public init() {}

    mutating func connect(_ node: Node, _ place: Int) {
        let path = ObjectType.environmentStore
        _store = node.environment[keyPath: path]
        let known = _store
        node.settingsRead.append { $0[keyPath: path] === known }
        if let known { watch(known, for: node, place) }
    }
}

extension ObservableObject {
    @usableFromInline
    package static var environmentStore: WritableKeyPath<EnvironmentValues, Self?> {
        return \EnvironmentValues[model: ModelKind<Self>()]
    }
}

@frozen
@propertyWrapper
public struct Environment<Value>: DynamicProperty, ConnectedProperty {
    @usableFromInline
    @frozen
    internal enum Content {
        case keyPath(KeyPath<EnvironmentValues, Value>)
        case value(Value)
    }

    @usableFromInline
    internal var content: Content

    @inlinable
    public init(_ keyPath: KeyPath<EnvironmentValues, Value>) { content = .keyPath(keyPath) }

    public var wrappedValue: Value {
        switch content {
        case let .value(value): return value
        case let .keyPath(path): return EnvironmentValues()[keyPath: path]
        }
    }

    @usableFromInline
    internal func error() -> Never { fatalError("Reading Environment<\(Value.self)> outside View.body") }

    mutating func connect(_ node: Node, _ place: Int) {
        guard case let .keyPath(path) = content else { return }
        let value = node.environment[keyPath: path]
        node.settingsRead.append { isSame($0[keyPath: path], value) }
        content = .value(value)
    }
}

extension Environment where Value: AnyObject, Value: Observable {
    public init(_ model: Value.Type) { content = .keyPath(\EnvironmentValues[needed: ModelKind<Value>()]) }
}

extension Environment {
    public init<Model: AnyObject & Observable>(_ model: Model.Type) where Value == Model? {
        content = .keyPath(\EnvironmentValues[model: ModelKind<Model>()])
    }
}

/// Where programs' own copies of `Environment` report a value read outside a view.
@usableFromInline
package enum Log {
    @usableFromInline
    package static let runtimeIssuesLog = OSLog(subsystem: "com.apple.runtime-issues", category: "SwiftUI")
}

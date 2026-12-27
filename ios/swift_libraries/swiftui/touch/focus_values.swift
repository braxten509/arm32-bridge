// Shares values from the focused part of a window.
//
// Used by controls and commands that follow focus.
// Uses UIKit responders, the view layout, and model bindings.
//
// Main parts, in order: focused values, readers, and view modifiers.

import Combine
import Dispatch
import Foundation
import Observation
import UIKit

public protocol FocusedValueKey {
    associatedtype Value
}

public struct FocusedValues: Equatable {
    private var values: [ObjectIdentifier: Any] = [:]
    private var comparisons: [ObjectIdentifier: (Any) -> Bool] = [:]

    @usableFromInline
    internal init() {}

    public subscript<Key: FocusedValueKey>(key: Key.Type) -> Key.Value? {
        get { return (values[ObjectIdentifier(key)] as? Kept<Key.Value>)?.value }
        set {
            let identity = ObjectIdentifier(key)
            values[identity] = newValue.map { Kept(value: $0) }
            comparisons[identity] = newValue.map { value in
                return { other in
                    guard let other = other as? Kept<Key.Value> else { return false }
                    return isSame(value, other.value)
                }
            }
        }
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        return lhs.values.count == rhs.values.count
            && rhs.values.allSatisfy { key, value in
                lhs.comparisons[key]?(value) == true
            }
    }
}

private struct FocusedModelKey<Model>: FocusedValueKey {
    typealias Value = Model
}

extension FocusedValues {
    private subscript<Model>(model key: FocusedModelKey<Model>) -> Model? {
        get { return self[FocusedModelKey<Model>.self] }
        set { self[FocusedModelKey<Model>.self] = newValue }
    }

    static func model<Model>(_ type: Model.Type) -> WritableKeyPath<Self, Model?> {
        return \FocusedValues[model: FocusedModelKey<Model>()]
    }
}

extension FocusedModelKey: Hashable {}

@propertyWrapper
public struct FocusedValue<Value>: DynamicProperty, ConnectedProperty {
    @frozen @usableFromInline
    internal enum Content {
        case keyPath(KeyPath<FocusedValues, Value?>)
        case value(Value?)
    }

    @usableFromInline
    internal var content: Content

    public init(_ keyPath: KeyPath<FocusedValues, Value?>) { content = .keyPath(keyPath) }

    public var wrappedValue: Value? {
        if case let .value(value) = content { return value }
        return nil
    }

    mutating func connect(_ node: Node, _ place: Int) {
        if case let .keyPath(path) = content { content = .value(focusStore(node).read()[keyPath: path]) }
    }
}

extension FocusedValue where Value: AnyObject & Observable {
    public init(_ objectType: Value.Type) { self.init(FocusedValues.model(objectType)) }
}

@propertyWrapper
public struct FocusedBinding<Value>: DynamicProperty, ConnectedProperty {
    @frozen @usableFromInline
    internal enum Content {
        case keyPath(KeyPath<FocusedValues, Binding<Value>?>)
        case value(Binding<Value>?)
    }

    @usableFromInline
    internal var content: Content

    public init(_ keyPath: KeyPath<FocusedValues, Binding<Value>?>) { content = .keyPath(keyPath) }

    private var binding: Binding<Value>? {
        if case let .value(value) = content { return value }
        return nil
    }

    public var wrappedValue: Value? {
        get { return binding?.wrappedValue }
        nonmutating set {
            if let newValue { binding?.wrappedValue = newValue }
        }
    }

    public var projectedValue: Binding<Value?> {
        guard let binding else { return .constant(nil) }
        return Binding(binding)
    }

    mutating func connect(_ node: Node, _ place: Int) {
        if case let .keyPath(path) = content { content = .value(focusStore(node).read()[keyPath: path]) }
    }
}

@frozen @propertyWrapper @MainActor @preconcurrency
public struct FocusedObject<ObjectType: ObservableObject>: DynamicProperty, @preconcurrency ConnectedProperty {
    @frozen @dynamicMemberLookup @MainActor @preconcurrency
    public struct Wrapper {
        internal let root: ObjectType

        public subscript<Part>(
            dynamicMember keyPath: ReferenceWritableKeyPath<ObjectType, Part>
        ) -> Binding<Part> { return binding(root, keyPath) }
    }

    @usableFromInline
    internal var _store: ObjectType?
    @usableFromInline
    internal var _seed = 0

    public init() {}
    public var wrappedValue: ObjectType? { return _store }
    public var projectedValue: Wrapper? { return _store.map { Wrapper(root: $0) } }

    mutating func connect(_ node: Node, _ place: Int) {
        _store = focusStore(node).read()[keyPath: FocusedValues.model(ObjectType.self)]
        if let model = _store {
            watch(model, for: node, place)
        } else {
            node.kept[place] = nil
        }
    }
}

private final class FocusStore {
    let values = KeptValue(FocusedValues())
    var sources: [Int: FocusSource] = [:]
    private var observers: [NSObjectProtocol] = []

    init() {
        let notifications: [Notification.Name] = [
            UITextField.textDidBeginEditingNotification, UITextField.textDidEndEditingNotification,
            UITextView.textDidBeginEditingNotification, UITextView.textDidEndEditingNotification,
        ]
        observers = notifications.map { name in
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                DispatchQueue.main.async { self?.refresh() }
            }
        }
    }

    deinit { observers.forEach { NotificationCenter.default.removeObserver($0) } }

    func refresh() {
        var combined = FocusedValues()
        for source in sources.values.sorted(by: { $0.number < $1.number }) {
            if source.wholeScene || source.holdsFocus { source.write(&combined) }
        }
        if combined != values.quietly { values.write(combined, .now) }
    }
}

private final class FocusSource {
    let number: Int
    var wholeScene = false
    var write: (inout FocusedValues) -> Void = { _ in }
    var parts: [PartsView] = []

    init(_ node: Node) { number = node.number }

    var holdsFocus: Bool { return onMain { parts.contains(where: containsFocus) } }

    @MainActor
    private func containsFocus(_ view: UIView) -> Bool {
        return view.isFirstResponder || view.isFocused || view.subviews.contains(where: containsFocus)
    }
}

private struct FocusStoreKey: EnvironmentKey {
    static let defaultValue: FocusStore? = nil
}

extension EnvironmentValues {
    mutating func keepFocusValues() { self[FocusStoreKey.self] = FocusStore() }
}

private func focusStore(_ node: Node) -> KeptValue<FocusedValues> {
    let store = storeForFocus(node).values
    store.watch(node)
    return store
}

/// Looks again which parts hold the focus, after it moved.
func refreshFocusedValues(_ node: Node) { storeForFocus(node).refresh() }

private func storeForFocus(_ node: Node) -> FocusStore {
    if let store = node.environment[FocusStoreKey.self] { return store }
    var root = node
    while let parent = root.parent { root = parent }
    if let kept = root.kept["focus store"] as? FocusStore { return kept }
    let store = FocusStore()
    root.kept["focus store"] = store
    return store
}

private nonisolated struct FocusWriter<Value>: ViewModifier {
    let path: WritableKeyPath<FocusedValues, Value?>
    let value: Value?
    let wholeScene: Bool
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let store = storeForFocus(node)
        let writer = modifier.value
        let source = node.kept["focus source"] as? FocusSource ?? FocusSource(node)
        if node.kept["focus source"] == nil {
            node.kept["focus source"] = source
            node.atEnd {
                store.sources[source.number] = nil
                store.refresh()
            }
        }
        store.sources[source.number] = source
        source.wholeScene = writer.wholeScene
        source.write = { $0[keyPath: writer.path] = writer.value }
        node.updates.watch(node) { store.refresh() }
        let made = body(_Graph(), inputs)
        if writer.wholeScene { return made }
        return made.gathering { items in
            source.parts = []
            return items.enumerated().map { index, item in
                grouped(item, inputs, "focus part \(index)") { source.parts.append($0) }
            }
        }
    }
}

extension View {
    nonisolated public func focusedValue<Value>(_ path: WritableKeyPath<FocusedValues, Value?>, _ value: Value)
        -> some View
    { return focusedValue(path, Optional.some(value)) }

    nonisolated public func focusedValue<Value>(_ path: WritableKeyPath<FocusedValues, Value?>, _ value: Value?)
        -> some View
    { return modifier(FocusWriter(path: path, value: value, wholeScene: false)) }

    nonisolated public func focusedSceneValue<Value>(_ path: WritableKeyPath<FocusedValues, Value?>, _ value: Value)
        -> some View
    { return focusedSceneValue(path, Optional.some(value)) }

    nonisolated public func focusedSceneValue<Value>(_ path: WritableKeyPath<FocusedValues, Value?>, _ value: Value?)
        -> some View
    { return modifier(FocusWriter(path: path, value: value, wholeScene: true)) }

    nonisolated public func focusedValue<Model: AnyObject & Observable>(_ object: Model?) -> some View {
        return focusedValue(FocusedValues.model(Model.self), object)
    }

    nonisolated public func focusedSceneValue<Model: AnyObject & Observable>(_ object: Model?) -> some View {
        return focusedSceneValue(FocusedValues.model(Model.self), object)
    }

    nonisolated public func focusedObject<Model: ObservableObject>(_ object: Model) -> some View {
        return focusedValue(FocusedValues.model(Model.self), object)
    }

    nonisolated public func focusedObject<Model: ObservableObject>(_ object: Model?) -> some View {
        return focusedValue(FocusedValues.model(Model.self), object)
    }

    nonisolated public func focusedSceneObject<Model: ObservableObject>(_ object: Model) -> some View {
        return focusedSceneValue(FocusedValues.model(Model.self), object)
    }

    nonisolated public func focusedSceneObject<Model: ObservableObject>(_ object: Model?) -> some View {
        return focusedSceneValue(FocusedValues.model(Model.self), object)
    }
}

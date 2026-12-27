// What views tell those above them: preferences, and places as anchors.
//
// Used by programs, and by bars, tabs and lists that ask the views inside for their titles and the
// like. Uses `_ViewOutputs.preferences`, which gathers them, and `Updates.watch` to see them change.
//
// Main parts, in order: `PreferenceKey`, writing and changing, being told of changes, views made
// from preferences, and anchors.

import CoreGraphics

public protocol PreferenceKey {
    associatedtype Value
    static var defaultValue: Value { get }
    static func reduce(value: inout Value, nextValue: () -> Value)
    static var _includesRemovedValues: Bool { get }
    static var _isReadableByHost: Bool { get }
    static func _preferenceValuesEqual(_ first: Value, _ second: Value) -> Bool
}

extension PreferenceKey {
    public static var _includesRemovedValues: Bool { return false }
    public static var _isReadableByHost: Bool { return false }
    public static func _preferenceValuesEqual(_ first: Value, _ second: Value) -> Bool { return isSame(first, second) }

    @inlinable
    public static func _delay<Shown: View>(_ transform: @escaping (_PreferenceValue<Self>) -> Shown) -> some View {
        return _DelayedPreferenceView(transform: transform)
    }

    /// The value that all of `kept` make together.
    static func whole(_ kept: [Any]) -> Value {
        let values = kept.compactMap { ($0 as? Kept<Value>)?.value }
        guard var whole = values.first else { return defaultValue }
        for value in values.dropFirst() { reduce(value: &whole) { value } }
        return whole
    }
}

extension PreferenceKey where Value: Equatable {
    public static func _preferenceValuesEqual(_ first: Value, _ second: Value) -> Bool { return first == second }
}

extension PreferenceKey where Value: ExpressibleByNilLiteral {
    public static var defaultValue: Value { return nil }
}

final class PreferenceTypes {
    private var registered: [ObjectIdentifier: any PreferenceKey.Type] = [:]

    func remember<Key: PreferenceKey>(_ key: Key.Type) {
        registered[ObjectIdentifier(key)] = key
    }

    func matches<Detached: _Detachable>(_ identifier: ObjectIdentifier, _ detachable: Detached.Type) -> Bool {
        guard let key = registered[identifier] else { return false }
        return Detached.matches(key: key)
    }
}

extension _ViewOutputs {
    func preference<Key: PreferenceKey>(_ key: Key.Type) -> Key.Value { return Key.whole(preferences(.init(key))) }

    /// The same with other values for `key`, made from those there were.
    func telling<Key: PreferenceKey>(_ key: Key.Type, _ change: @escaping ([Any]) -> [Any]) -> _ViewOutputs {
        return _ViewOutputs(entries: entries) { asked in
            asked == ObjectIdentifier(key) ? change(preferences(asked)) : preferences(asked)
        }
    }
}

// MARK: Writing and changing

@frozen
nonisolated public struct _PreferenceWritingModifier<Key: PreferenceKey>: ViewModifier {
    public var value: Key.Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(key: Key.Type = Key.self, value: Key.Value) { self.value = value }

    public static func _makeView(
        modifier: _GraphValue<_PreferenceWritingModifier<Key>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        inputs.around.preferenceTypes?.remember(Key.self)
        let value = Kept(value: modifier.value.value)
        return body(_Graph(), inputs).telling(Key.self) { _ in [value] }
    }
}

@frozen
nonisolated public struct _PreferenceTransformModifier<Key: PreferenceKey>: ViewModifier {
    public var transform: (inout Key.Value) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(key: Key.Type = Key.self, transform: @escaping (inout Key.Value) -> Void) {
        self.transform = transform
    }

    public static func _makeView(
        modifier: _GraphValue<_PreferenceTransformModifier<Key>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        inputs.around.preferenceTypes?.remember(Key.self)
        let transform = modifier.value.transform
        return body(_Graph(), inputs).telling(Key.self) {
            var whole = Key.whole($0)
            transform(&whole)
            return [Kept(value: whole)]
        }
    }
}

@frozen
nonisolated public struct _PreferenceActionModifier<Key: PreferenceKey>: ViewModifier where Key.Value: Equatable {
    public var action: (Key.Value) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(action: @escaping (Key.Value) -> Void) { self.action = action }

    public static func _makeView(
        modifier: _GraphValue<_PreferenceActionModifier<Key>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        inputs.around.preferenceTypes?.remember(Key.self)
        let (action, node) = (modifier.value.action, inputs.node)
        let made = body(_Graph(), inputs)
        node.updates.watch(node) { [unowned node] in
            let value = made.preference(Key.self)
            let last = (node.kept["told"] as? Kept<Key.Value>)?.value
            guard last.map({ $0 != value }) ?? true else { return }
            node.kept["told"] = Kept(value: value)
            node.updates.afterwards(.changed) { action(value) }
        }
        return made
    }
}

// MARK: Views made from preferences

/// The place of a preference that is only known once the views are made.
public struct _PreferenceValue<Key: PreferenceKey> {
    fileprivate let source: PreferenceSource<Key>

    @inlinable
    public func _force<Shown: View>(
        _ transform: @escaping (Key.Value) -> Shown
    ) -> _PreferenceReadingView<Key, Shown> { return _PreferenceReadingView(value: self, transform: transform) }
}

private final class PreferenceSource<Key: PreferenceKey> {
    var values: () -> [Any] = { [] }
    private var isAsking = false

    /// The value now. What the asking view itself tells doesn't count.
    var value: Key.Value {
        guard !isAsking else { return Key.defaultValue }
        isAsking = true
        defer { isAsking = false }
        return Key.whole(values())
    }
}

@frozen
nonisolated public struct _DelayedPreferenceView<Key: PreferenceKey, Content: View>: View {
    public var transform: (_PreferenceValue<Key>) -> Content
    public typealias Body = Never
    @inlinable
    nonisolated public init(transform: @escaping (_PreferenceValue<Key>) -> Content) { self.transform = transform }

    nonisolated public init(key: Key.Type, transform: @escaping (_PreferenceValue<Key>) -> Content) {
        self.transform = transform
    }

    public static func _makeView(
        view: _GraphValue<_DelayedPreferenceView<Key, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let node = inputs.node
        inputs.around.preferenceTypes?.remember(Key.self)
        let source = node.kept["source"] as? PreferenceSource<Key> ?? PreferenceSource()
        node.kept["source"] = source
        let made = make(node.reading { view.value.transform(_PreferenceValue(source: source)) }, 0, inputs)
        source.values = { made.preferences(ObjectIdentifier(Key.self)) }
        return made
    }
}

@frozen
nonisolated public struct _PreferenceReadingView<Key: PreferenceKey, Content: View>: View {
    public var value: _PreferenceValue<Key>
    public var transform: (Key.Value) -> Content
    public typealias Body = Never
    @inlinable
    nonisolated public init(value: _PreferenceValue<Key>, transform: @escaping (Key.Value) -> Content) {
        self.value = value
        self.transform = transform
    }

    public static func _makeView(
        view: _GraphValue<_PreferenceReadingView<Key, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let (source, transform) = (view.value.value.source, view.value.transform)
        return late(inputs, Key.self, { source.value }, transform)
    }
}

/// A view made from a value that is only known while the screen is laid out, and again when that changes.
private func late<Key: PreferenceKey, Content: View>(
    _ inputs: _ViewInputs, _ key: Key.Type, _ value: @escaping () -> Key.Value,
    _ transform: @escaping (Key.Value) -> Content
) -> _ViewOutputs {
    let node = inputs.node
    var used: Kept<Key.Value>?
    node.keep("late")
    let content = { [unowned node] () -> _ViewOutputs in
        let now = value()
        if let used, Key._preferenceValuesEqual(used.value, now) { return node.outputsOfChild("late") }
        used = Kept(value: now)
        return make(node.reading { transform(now) }, "late", inputs)
    }
    node.updates.watch(node) { [unowned node] in
        if let used, !Key._preferenceValuesEqual(used.value, value()) { node.updates.arrangeAgain() }
    }
    return _ViewOutputs(
        entries: { content().entries() }, preferences: { [unowned node] in node.outputsOfChild("late").preferences($0) }
    )
}

@frozen
nonisolated public struct _OverlayPreferenceModifier<Key: PreferenceKey, Overlay: View>: ViewModifier {
    public var transform: (Key.Value) -> Overlay
    public var alignment: Alignment
    public typealias Body = Never
    @inlinable
    nonisolated public init(alignment: Alignment, @ViewBuilder transform: @escaping (Key.Value) -> Overlay) {
        self.transform = transform
        self.alignment = alignment
    }

    public static func _makeView(
        modifier: _GraphValue<_OverlayPreferenceModifier<Key, Overlay>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return beside(
            inputs, body(_Graph(), inputs), modifier.value.transform, modifier.value.alignment, isBehind: false)
    }

    /// The view that `transform` makes of what `made` tells, over or behind that one.
    fileprivate static func beside(
        _ inputs: _ViewInputs, _ made: _ViewOutputs, _ transform: @escaping (Key.Value) -> Overlay,
        _ alignment: Alignment, isBehind: Bool
    ) -> _ViewOutputs {
        let side = late(inputs, Key.self, { made.preference(Key.self) }, transform)
        return _ViewOutputs(
            items: {
                let base = layered(made.items(), .center)
                return [base.with({ layered(side.items(), .center) }, alignment, isBehind: isBehind)]
            }, preferences: { made.preferences($0) + side.preferences($0) })
    }
}

@frozen
nonisolated public struct _BackgroundPreferenceModifier<Key: PreferenceKey, Overlay: View>: ViewModifier {
    public var transform: (Key.Value) -> Overlay
    public var alignment: Alignment
    public typealias Body = Never
    @inlinable
    nonisolated public init(alignment: Alignment, @ViewBuilder transform: @escaping (Key.Value) -> Overlay) {
        self.transform = transform
        self.alignment = alignment
    }

    public static func _makeView(
        modifier: _GraphValue<_BackgroundPreferenceModifier<Key, Overlay>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return _OverlayPreferenceModifier<Key, Overlay>.beside(
            inputs, body(_Graph(), inputs), modifier.value.transform, modifier.value.alignment, isBehind: true)
    }
}

extension View {
    @inlinable
    nonisolated public func preference<Key: PreferenceKey>(key: Key.Type = Key.self, value: Key.Value) -> some View {
        return modifier(_PreferenceWritingModifier<Key>(value: value))
    }
    @inlinable
    nonisolated public func transformPreference<Key: PreferenceKey>(
        _ key: Key.Type = Key.self, _ callback: @escaping (inout Key.Value) -> Void
    ) -> some View { return modifier(_PreferenceTransformModifier<Key>(transform: callback)) }
    @inlinable
    nonisolated public func onPreferenceChange<Key: PreferenceKey>(
        _ key: Key.Type = Key.self, perform action: @escaping (Key.Value) -> Void
    ) -> some View where Key.Value: Equatable { return modifier(_PreferenceActionModifier<Key>(action: action)) }
    @inlinable
    nonisolated public func overlayPreferenceValue<Key: PreferenceKey, Shown: View>(
        _ key: Key.Type, alignment: Alignment = .center, @ViewBuilder _ transform: @escaping (Key.Value) -> Shown
    ) -> some View {
        return modifier(_OverlayPreferenceModifier<Key, Shown>(alignment: alignment, transform: transform))
    }
    @inlinable
    nonisolated public func backgroundPreferenceValue<Key: PreferenceKey, Shown: View>(
        _ key: Key.Type, alignment: Alignment = .center, @ViewBuilder _ transform: @escaping (Key.Value) -> Shown
    ) -> some View {
        return modifier(_BackgroundPreferenceModifier<Key, Shown>(alignment: alignment, transform: transform))
    }
}

extension View {
    nonisolated public func overlayPreferenceValue<Key: PreferenceKey, Shown: View>(
        _ key: Key.Type = Key.self, @ViewBuilder _ transform: @escaping (Key.Value) -> Shown
    ) -> some View {
        return overlayPreferenceValue(key, alignment: .center, transform)
    }

    nonisolated public func backgroundPreferenceValue<Key: PreferenceKey, Shown: View>(
        _ key: Key.Type = Key.self, @ViewBuilder _ transform: @escaping (Key.Value) -> Shown
    ) -> some View {
        return backgroundPreferenceValue(key, alignment: .center, transform)
    }
}

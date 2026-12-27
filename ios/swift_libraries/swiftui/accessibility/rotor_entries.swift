// The entries that an accessibility rotor goes through, and the views that they lead to.
//
// Used by `accessibility_rotors.swift` and by programs' lists of entries.
// Uses the names of `Namespace` to find the views on the screen.
//
// Main parts, in order: an entry, the protocol of entries, their builder, and the marks on views.

import UIKit

public struct AccessibilityRotorEntry<ID: Hashable> {
    let label: Text?
    let title: String?
    let id: ID?
    let namespace: Namespace.ID?
    let textRange: Range<String.Index>?
    let prepare: () -> Void

    private init(
        label: Text? = nil, title: String? = nil, id: ID?, namespace: Namespace.ID?,
        textRange: Range<String.Index>?, prepare: @escaping () -> Void
    ) {
        self.label = label
        self.title = title
        self.id = id
        self.namespace = namespace
        self.textRange = textRange
        self.prepare = prepare
    }

    public init(_ label: Text, id: ID, textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}) {
        self.init(label: label, id: id, namespace: nil, textRange: textRange, prepare: prepare)
    }

    public init(
        _ label: Text, id: ID, in namespace: Namespace.ID,
        textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}
    ) {
        self.init(label: label, id: id, namespace: namespace, textRange: textRange, prepare: prepare)
    }

    public init(
        _ labelKey: LocalizedStringKey, id: ID,
        textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}
    ) {
        self.init(Text(labelKey), id: id, textRange: textRange, prepare: prepare)
    }

    public init(
        _ labelKey: LocalizedStringKey, id: ID, in namespace: Namespace.ID,
        textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}
    ) {
        self.init(Text(labelKey), id: id, in: namespace, textRange: textRange, prepare: prepare)
    }

    @_disfavoredOverload
    public init<Label: StringProtocol>(
        _ label: Label, id: ID, textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}
    ) {
        self.init(title: String(label), id: id, namespace: nil, textRange: textRange, prepare: prepare)
    }

    @_disfavoredOverload
    public init<Label: StringProtocol>(
        _ label: Label, _ id: ID, in namespace: Namespace.ID,
        textRange: Range<String.Index>? = nil, prepare: @escaping () -> Void = {}
    ) {
        self.init(title: String(label), id: id, namespace: namespace, textRange: textRange, prepare: prepare)
    }

    public init(
        _ label: Text? = nil, textRange: Range<String.Index>, prepare: @escaping () -> Void = {}
    ) where ID == Never {
        self.init(label: label, id: nil, namespace: nil, textRange: textRange, prepare: prepare)
    }

    public init(
        _ labelKey: LocalizedStringKey, textRange: Range<String.Index>, prepare: @escaping () -> Void = {}
    ) {
        self.init(label: Text(labelKey), id: nil, namespace: nil, textRange: textRange, prepare: prepare)
    }

    @_disfavoredOverload
    public init<Label: StringProtocol>(
        _ label: Label, textRange: Range<String.Index>, prepare: @escaping () -> Void = {}
    ) where ID == Never {
        self.init(title: String(label), id: nil, namespace: nil, textRange: textRange, prepare: prepare)
    }
}

public struct _AccessibilityRotorEntryInputs {}

public struct _AccessibilityRotorEntryOutputs {
    var entries: [RotorDestination]
}

struct RotorDestination {
    let id: AnyHashable?
    let namespace: Namespace.ID?
    let label: String?
    let textRange: Range<String.Index>?
    let prepare: () -> Void
}

@MainActor @preconcurrency
public protocol AccessibilityRotorContent {
    associatedtype Body: AccessibilityRotorContent
    @AccessibilityRotorContentBuilder var body: Body { get }

    nonisolated static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs

    nonisolated static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int?
}

extension AccessibilityRotorContent {
    nonisolated public static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return onMain { Body._makeEntries(content: _GraphValue(content.value.body), inputs: inputs) }
    }

    nonisolated public static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? { return nil }
}

extension AccessibilityRotorContent where Body == Never {
    public var body: Never { fatalError("A rotor entry has no body") }
}

extension Never: AccessibilityRotorContent {
    nonisolated public static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs { return _AccessibilityRotorEntryOutputs(entries: []) }
    nonisolated public static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? { return 0 }
}

extension AccessibilityRotorEntry: AccessibilityRotorContent {
    public typealias Body = Never
    public var body: Never { return fatalError("A rotor entry has no body") }

    nonisolated public static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        let value = content.value
        return _AccessibilityRotorEntryOutputs(entries: [
            RotorDestination(
                id: value.id.map(AnyHashable.init), namespace: value.namespace,
                label: value.title ?? value.label?._resolveText(in: EnvironmentValues()), textRange: value.textRange,
                prepare: value.prepare)
        ])
    }

    nonisolated public static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? { return 1 }
}

func rotorEntries<Content: AccessibilityRotorContent>(_ value: Content) -> [RotorDestination] {
    return Content._makeEntries(content: _GraphValue(value), inputs: _AccessibilityRotorEntryInputs()).entries
}

@usableFromInline @frozen @MainActor @preconcurrency
internal struct AccessibilityOptionalRotorContent<Content: AccessibilityRotorContent>: AccessibilityRotorContent {
    @usableFromInline var content: Content?
    @usableFromInline typealias Body = Never
    @usableFromInline var body: Never { return fatalError("An optional rotor entry has no body") }
    @usableFromInline init(_ content: Content?) { self.content = content }

    @usableFromInline nonisolated static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return onMain { _AccessibilityRotorEntryOutputs(entries: content.value.content.map(rotorEntries) ?? []) }
    }
}

@usableFromInline @frozen @MainActor @preconcurrency
internal struct AccessibilityTupleRotorContent<Values>: AccessibilityRotorContent {
    @usableFromInline var value: Values
    @usableFromInline typealias Body = Never
    @usableFromInline var body: Never { return fatalError("A list of rotor entries has no body") }
    @usableFromInline init(_ value: Values) { self.value = value }

    @usableFromInline nonisolated static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? {
        return nil
    }

    @usableFromInline nonisolated static func _makeEntries(
        content: _GraphValue<Self>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return onMain {
            let entries = Mirror(reflecting: content.value.value).children.flatMap { child -> [RotorDestination] in
                guard let component = child.value as? any AccessibilityRotorContent else { return [] }
                return rotorEntries(component)
            }
            return _AccessibilityRotorEntryOutputs(entries: entries)
        }
    }
}

extension Group: AccessibilityRotorContent where Content: AccessibilityRotorContent {
    @MainActor @preconcurrency public var body: Never { return fatalError("A rotor group has no body") }

    public init(@AccessibilityRotorContentBuilder content: () -> Content) { self.init(_content: content()) }
    nonisolated public static func _makeEntries(
        content: _GraphValue<Group<Content>>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return Content._makeEntries(content: _GraphValue(content.value.content), inputs: inputs)
    }
}

extension ForEach: AccessibilityRotorContent where Content: AccessibilityRotorContent {
    @MainActor @preconcurrency public var body: Never { return fatalError("A rotor group has no body") }

    public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @AccessibilityRotorContentBuilder content: @escaping (Data.Element) -> Content
    ) { self = .create(data, id: id, content: content) }
    nonisolated public static func _makeEntries(
        content: _GraphValue<ForEach<Data, ID, Content>>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        let list = content.value
        return onMain {
            _AccessibilityRotorEntryOutputs(entries: list.data.flatMap { rotorEntries(list.content($0)) })
        }
    }

    nonisolated public static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? { return nil }
}

extension Optional: AccessibilityRotorContent where Wrapped: AccessibilityRotorContent {
    @_implements(AccessibilityRotorContent, Body) public typealias RotorBody = Never

    nonisolated public static func _makeEntries(
        content: _GraphValue<Wrapped?>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return onMain { _AccessibilityRotorEntryOutputs(entries: content.value.map { rotorEntries($0) } ?? []) }
    }
}

extension TupleContent: AccessibilityRotorContent where repeat each Content: AccessibilityRotorContent {
    @_implements(AccessibilityRotorContent, Body) public typealias RotorBody = Never

    nonisolated public static func _entryCount(inputs: _AccessibilityRotorEntryInputs) -> Int? { return nil }

    nonisolated public static func _makeEntries(
        content: _GraphValue<TupleContent<repeat each Content>>, inputs: _AccessibilityRotorEntryInputs
    ) -> _AccessibilityRotorEntryOutputs {
        return onMain {
            var entries: [RotorDestination] = []
            for part in repeat each content.value.content { entries.append(contentsOf: rotorEntries(part)) }
            return _AccessibilityRotorEntryOutputs(entries: entries)
        }
    }
}

extension ForEach where ID == Data.Element.ID, Content: AccessibilityRotorContent, Data.Element: Identifiable {
    public init(_ data: Data, @AccessibilityRotorContentBuilder content: @escaping (Data.Element) -> Content) {
        self = .create(data, content: content)
    }
}

@resultBuilder
public struct AccessibilityRotorContentBuilder {
    public static func buildExpression<Content: AccessibilityRotorContent>(_ content: Content) -> Content {
        return content
    }

    public static func buildBlock<Content: AccessibilityRotorContent>(_ content: Content)
        -> some AccessibilityRotorContent
    {
        return content
    }

    @_disfavoredOverload
    public static func buildBlock<each Content: AccessibilityRotorContent>(_ content: repeat each Content)
        -> some AccessibilityRotorContent
    {
        return onMain { AccessibilityTupleRotorContent((repeat each content)) }
    }

    public static func buildIf<Content: AccessibilityRotorContent>(_ content: Content?)
        -> some AccessibilityRotorContent
    {
        return onMain { AccessibilityOptionalRotorContent(content) }
    }
}

struct RotorTargetsKey: EnvironmentKey {
    static let defaultValue: RotorTargets? = nil
}

final class RotorTargets {
    var views: [MatchedPlaceKey: WeakRotorTarget] = [:]
}

struct WeakRotorTarget {
    weak var view: PartsView?
}

private nonisolated struct RotorTarget: ViewModifier {
    let key: MatchedPlaceKey
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        let key = modifier.value.key
        guard let targets = inputs.environment[RotorTargetsKey.self] else { return made }
        return made.gathering { items in
            guard !items.isEmpty else { return [] }
            let target = items.count == 1 ? items[0] : layered(items, .center)
            return [
                grouped(target, inputs, "rotor target") { view in
                    targets.views[key] = WeakRotorTarget(view: view)
                }
            ]
        }
    }
}

extension View {
    nonisolated public func accessibilityRotorEntry<ID: Hashable>(id: ID, in namespace: Namespace.ID) -> some View {
        return modifier(RotorTarget(key: MatchedPlaceKey(namespace: namespace, id: AnyHashable(id))))
    }
}

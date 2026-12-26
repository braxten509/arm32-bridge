// What changes the look, place or behavior of another view.
//
// Used by every program's views, which hold these types themselves: their fields lie as on an
// iPhone. Uses `Node` for what is kept, and `Item` for sizes and places.
//
// Main parts, in order: `ViewModifier` and `ModifiedContent`, telling a program of changes, settings
// for the views below, sizes and places, looks, and calls that need nothing done here.

import Combine
import Foundation
import Observation
import UIKit

@preconcurrency
@MainActor
public protocol ViewModifier {
    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs
    nonisolated static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs
    nonisolated static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int?
    associatedtype Body: View
    @ViewBuilder
    func body(content: Content) -> Body
    typealias Content = _ViewModifier_Content<Self>
}

extension ViewModifier {
    /// Makes a program's own modifier: its body is made, with the changed view somewhere inside.
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let changed = node.kept["content"] as? ChangedContent ?? ChangedContent()
            node.kept["content"] = changed
            changed.made = body
            changed.version += 1
            let made = make(ModifierBody(modifier: modifier.value, content: changed), 1, inputs)
            changed.makeOthers(inputs.environment)
            return made
        }
    }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs { return _ViewListOutputs() }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return nil }

    @inlinable
    nonisolated public func concat<Other>(_ modifier: Other) -> ModifiedContent<Self, Other> {
        return .init(content: self, modifier: modifier)
    }
}

extension ViewModifier where Body == Never {
    public func body(content: Content) -> Never { fatalError("\(Self.self) has no body") }
}

/// The view a program's own modifier changes, wherever its body put it.
private final class ChangedContent {
    var made: (_Graph, _ViewInputs) -> _ViewOutputs = { _, _ in .none }
    var version = 0
    private var places: [(node: WeakNode, version: Int)] = []

    func make(_ inputs: _ViewInputs) -> _ViewOutputs {
        places.removeAll { $0.node.node == nil || $0.node.node === inputs.node }
        places.append((WeakNode(node: inputs.node), version))
        return made(_Graph(), inputs)
    }

    /// Makes the content anew where the modifier's own body had no reason to be.
    func makeOthers(_ environment: EnvironmentValues) {
        for place in places where place.version != version {
            guard let node = place.node.node, !node.isGone else { continue }
            node.isStale = true
            node.again?(node.environment)
        }
    }
}

private struct ModifierBody<Modifier: ViewModifier>: View {
    let modifier: Modifier
    let content: ChangedContent
    typealias Body = Never

    nonisolated static func _makeView(
        view: _GraphValue<ModifierBody<Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return onMain {
            var connected = view.value.modifier
            inputs.node.isPicky = true
            connectProperties(of: &connected, to: inputs.node)
            let content = _ViewModifier_Content<Modifier>(content: view.value.content)
            return make(inputs.node.reading { connected.body(content: content) }, 0, inputs)
        }
    }
}

nonisolated public struct _ViewModifier_Content<Modifier: ViewModifier>: View {
    fileprivate let content: ChangedContent
    public typealias Body = Never
    public static func _makeView(
        view: _GraphValue<_ViewModifier_Content<Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return view.value.content.make(inputs) }
}

@frozen
public struct ModifiedContent<Content, Modifier> {
    public typealias Body = Never
    public var content: Content
    public var modifier: Modifier
    @inlinable
    nonisolated public init(content: Content, modifier: Modifier) {
        self.content = content
        self.modifier = modifier
    }
}

extension ModifiedContent: View where Content: View, Modifier: ViewModifier {
    nonisolated public static func _makeView(
        view: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let content = view.value.content
        return Modifier._makeView(modifier: _GraphValue(view.value.modifier), inputs: inputs) { _, inputs in
            make(content, 0, inputs)
        }
    }
}

extension ModifiedContent: ViewModifier where Content: ViewModifier, Modifier: ViewModifier {
    nonisolated public static func _makeView(
        modifier: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let both = modifier.value
        // Each of the two gets a node of its own below this one.
        return Modifier._makeView(modifier: _GraphValue(both.modifier), inputs: inputs) { _, inputs in
            let inner = _ViewInputs(
                node: inputs.node.child("inner", Content.self), environment: inputs.environment)
            return Content._makeView(modifier: _GraphValue(both.content), inputs: inner, body: body)
        }
    }
}

extension View {
    @inlinable
    nonisolated public func modifier<Modifier>(_ modifier: Modifier) -> ModifiedContent<Self, Modifier> {
        return .init(content: self, modifier: modifier)
    }
}

// MARK: Telling a program of changes

@frozen
nonisolated public struct _AppearanceActionModifier: ViewModifier {
    public var appear: (() -> Void)?
    public var disappear: (() -> Void)?
    public typealias Body = Never
    @inlinable
    nonisolated public init(appear: (() -> Void)? = nil, disappear: (() -> Void)? = nil) {
        self.appear = appear
        self.disappear = disappear
    }

    public static func _makeView(
        modifier: _GraphValue<_AppearanceActionModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let isNew = node.kept["disappear"] == nil
        node.kept["disappear"] = Kept(value: modifier.value.disappear)
        if isNew {
            if let appear = modifier.value.appear { node.updates.afterwards { appear() } }
            node.endings.append { [unowned node] in
                (node.kept["disappear"] as? Kept<(() -> Void)?>)?.value?()
            }
        }
        return body(_Graph(), inputs)
    }
}

/// Runs `action` with the old value and the new one, once the screen shows the new one.
private func tellOfChange<Value: Equatable>(
    to value: Value, _ node: Node, isTellingFirst: Bool, _ action: @escaping (Value, Value) -> Void
) {
    let last = node.kept["value"] as? Kept<Value>
    node.kept["value"] = Kept(value: value)
    guard last.map({ $0.value != value }) ?? isTellingFirst else { return }
    node.updates.afterwards(.changed) { action(last?.value ?? value, value) }
}

@frozen
nonisolated public struct _ValueActionModifier<Value: Equatable>: ViewModifier {
    public typealias Body = Never
    public var value: Value
    public var action: (Value) -> Void
    @inlinable
    nonisolated public init(value: Value, action: @escaping (Value) -> Void) {
        (self.value, self.action) = (value, action)
    }

    public static func _makeView(
        modifier: _GraphValue<_ValueActionModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let action = modifier.value.action
        let made = body(_Graph(), inputs)
        tellOfChange(to: modifier.value.value, inputs.node, isTellingFirst: false) { action($1) }
        return made
    }
}

extension _ValueActionModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<_ValueActionModifier<Value>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let action = modifier.value.action
        let made = body(_Graph(), inputs)
        tellOfChange(to: modifier.value.value, inputs.node, isTellingFirst: false) { action($1) }
        return made
    }
}

/// The newer way to be told, with the old value too.
struct ChangeModifier<Value: Equatable>: ViewModifier, _SceneModifier {
    typealias Body = Never
    let value: Value
    let isTellingFirst: Bool
    let action: (Value, Value) -> Void

    nonisolated init(_ value: Value, _ isTellingFirst: Bool, _ action: @escaping (Value, Value) -> Void) {
        (self.value, self.isTellingFirst, self.action) = (value, isTellingFirst, action)
    }

    nonisolated static func _makeView(
        modifier: _GraphValue<ChangeModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let change = modifier.value
        let made = body(_Graph(), inputs)
        tellOfChange(to: change.value, inputs.node, isTellingFirst: change.isTellingFirst, change.action)
        return made
    }

    nonisolated static func _makeScene(
        modifier: _GraphValue<ChangeModifier<Value>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let change = modifier.value
        let made = body(_Graph(), inputs)
        tellOfChange(to: change.value, inputs.node, isTellingFirst: change.isTellingFirst, change.action)
        return made
    }
}

extension View {
    @inlinable
    nonisolated public func onAppear(perform action: (() -> Void)? = nil) -> some View {
        return modifier(_AppearanceActionModifier(appear: action, disappear: nil))
    }
    @inlinable
    nonisolated public func onDisappear(perform action: (() -> Void)? = nil) -> some View {
        return modifier(_AppearanceActionModifier(appear: nil, disappear: action))
    }
    @inlinable
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, perform action: @escaping (_ newValue: Value) -> Void
    ) -> some View { return modifier(_ValueActionModifier(value: value, action: action)) }
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, initial: Bool = false, _ action: @escaping (_ oldValue: Value, _ newValue: Value) -> Void
    ) -> some View { return modifier(ChangeModifier(value, initial, action)) }
    nonisolated public func onChange<Value: Equatable>(
        of value: Value, initial: Bool = false, _ action: @escaping () -> Void
    ) -> some View { return modifier(ChangeModifier(value, initial) { _, _ in action() }) }
}

@frozen
nonisolated public struct SubscriptionView<PublisherType: Publisher, Content: View>: View
where PublisherType.Failure == Never {
    public var content: Content
    public var publisher: PublisherType
    public var action: (PublisherType.Output) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        content: Content, publisher: PublisherType, action: @escaping (PublisherType.Output) -> Void
    ) {
        self.content = content
        self.publisher = publisher
        self.action = action
    }

    public static func _makeView(
        view: _GraphValue<SubscriptionView<PublisherType, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let view = view.value
        let last = node.kept["publisher"] as? Kept<PublisherType>
        node.kept["publisher"] = Kept(value: view.publisher)
        node.kept["action"] = Kept(value: view.action)
        let made = make(view.content, 0, inputs)
        // The same publisher is kept: a timer would begin anew with each change of the screen.
        if last.map({ !isSame($0.value, view.publisher) }) ?? true {
            node.updates.afterwards(.subscribed) { [weak node] in
                node?.kept["subscription"] = view.publisher.sink { value in
                    (node?.kept["action"] as? Kept<(PublisherType.Output) -> Void>)?.value(value)
                }
            }
        }
        return made
    }
}

/// Starts work that goes on beside the screen, and stops it with its view.
private func start(_ node: Node, _ work: @escaping () -> Task<Void, Never>) {
    guard node.kept["task"] == nil else { return }
    node.kept["task"] = true
    node.updates.afterwards { [weak node] in
        guard let node, !node.isGone else { return }
        let task = work()
        node.endings.append { task.cancel() }
    }
}

@frozen
nonisolated public struct _TaskModifier: ViewModifier {
    public typealias Body = Never
    nonisolated public var action: @Sendable () async -> Void
    public var priority: TaskPriority
    @inlinable
    nonisolated public init(priority: TaskPriority, action: @escaping @Sendable () async -> Void) {
        self.priority = priority
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<_TaskModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (action, priority) = (modifier.value.action, modifier.value.priority)
        start(inputs.node) { Task(priority: priority) { @MainActor in await action() } }
        return body(_Graph(), inputs)
    }
}

nonisolated public struct _TaskModifier2: ViewModifier {
    public typealias Body = Never
    private let priority: TaskPriority
    private let action: @isolated(any) () async -> Void

    @usableFromInline
    nonisolated internal init(
        name: String, executorPreference taskExecutor: (any TaskExecutor)?, priority: TaskPriority,
        action: sending @escaping @isolated(any) () async -> Void
    ) {
        self.priority = priority
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<_TaskModifier2>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        nonisolated(unsafe) let action = modifier.value.action
        let priority = modifier.value.priority
        start(inputs.node) { Task(priority: priority) { await action() } }
        return body(_Graph(), inputs)
    }
}

// MARK: Settings for the views below

public protocol _GraphInputsModifier {
    static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs)
}

/// The settings with one changed. The same change to the same settings gives the same ones again,
/// so that views below see no difference.
private func changed(
    _ inputs: _ViewInputs, isSameChange: Bool, _ change: (inout EnvironmentValues) -> Void
) -> _ViewInputs {
    let node = inputs.node
    var inputs = inputs
    if isSameChange, let last = node.kept["settings"] as? (before: Int, after: EnvironmentValues),
        last.before == inputs.environment.stamp {
        inputs.environment = last.after
        return inputs
    }
    let before = inputs.environment.stamp
    change(&inputs.environment)
    node.kept["settings"] = (before: before, after: inputs.environment)
    return inputs
}

@frozen
nonisolated public struct _EnvironmentKeyWritingModifier<Value>: ViewModifier, _GraphInputsModifier {
    public var keyPath: WritableKeyPath<EnvironmentValues, Value>
    public var value: Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(keyPath: WritableKeyPath<EnvironmentValues, Value>, value: Value) {
        self.keyPath = keyPath
        self.value = value
    }

    public static func _makeInputs(
        modifier: _GraphValue<_EnvironmentKeyWritingModifier<Value>>, inputs: inout _GraphInputs
    ) { inputs.environment[keyPath: modifier.value.keyPath] = modifier.value.value }

    public static func _makeView(
        modifier: _GraphValue<_EnvironmentKeyWritingModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (path, value) = (modifier.value.keyPath, modifier.value.value)
        let last = inputs.node.kept["value"] as? Kept<Value>
        inputs.node.kept["value"] = Kept(value: value)
        let isSameChange = last.map { isSame($0.value, value) } ?? false
        return body(_Graph(), changed(inputs, isSameChange: isSameChange) { $0[keyPath: path] = value })
    }
}

@frozen
nonisolated public struct _EnvironmentKeyTransformModifier<Value>: ViewModifier, _GraphInputsModifier {
    public var keyPath: WritableKeyPath<EnvironmentValues, Value>
    public var transform: (inout Value) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        keyPath: WritableKeyPath<EnvironmentValues, Value>, transform: @escaping (inout Value) -> Void
    ) {
        self.keyPath = keyPath
        self.transform = transform
    }

    public static func _makeInputs(
        modifier: _GraphValue<_EnvironmentKeyTransformModifier<Value>>, inputs: inout _GraphInputs
    ) { modifier.value.transform(&inputs.environment[keyPath: modifier.value.keyPath]) }

    public static func _makeView(
        modifier: _GraphValue<_EnvironmentKeyTransformModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (path, transform) = (modifier.value.keyPath, modifier.value.transform)
        return body(_Graph(), changed(inputs, isSameChange: false) { transform(&$0[keyPath: path]) })
    }
}

extension View {
    @inlinable
    nonisolated public func environment<Value>(
        _ keyPath: WritableKeyPath<EnvironmentValues, Value>, _ value: Value
    ) -> some View { return modifier(_EnvironmentKeyWritingModifier(keyPath: keyPath, value: value)) }
    @inlinable
    nonisolated public func environmentObject<Model: ObservableObject>(_ object: Model) -> some View {
        return environment(Model.environmentStore, object)
    }
    nonisolated public func environment<Model: AnyObject & Observable>(_ object: Model?) -> some View {
        return environment(\.[model: ModelKind<Model>()], object)
    }
}

// MARK: Sizes and places

/// Changes each part the view below has.
private func changing(
    _ inputs: _ViewInputs, _ body: (_Graph, _ViewInputs) -> _ViewOutputs, _ change: @escaping (Item) -> Item
) -> _ViewOutputs {
    let made = body(_Graph(), inputs)
    return _ViewOutputs { made.items().map(change) }
}

@frozen
nonisolated public struct _SafeAreaIgnoringLayout: ViewModifier {
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated public init(edges: Edge.Set = .all) { self.edges = edges }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

@frozen
nonisolated public struct _SafeAreaRegionsIgnoringLayout: ViewModifier {
    public var regions: SafeAreaRegions
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated package init(regions: SafeAreaRegions, edges: Edge.Set) {
        self.regions = regions
        self.edges = edges
    }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaRegionsIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

@frozen
nonisolated public struct _FrameLayout: ViewModifier {
    internal let width: CGFloat?
    internal let height: CGFloat?
    internal let alignment: Alignment
    public typealias Body = Never
    @usableFromInline
    nonisolated package init(width: CGFloat?, height: CGFloat?, alignment: Alignment) {
        (self.width, self.height, self.alignment) = (width, height, alignment)
    }
    public static func _makeView(
        modifier: _GraphValue<_FrameLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let frame = modifier.value
        return changing(inputs, body) { framed($0, width: frame.width, height: frame.height, frame.alignment) }
    }
}

@frozen
nonisolated public struct _FlexFrameLayout: ViewModifier {
    internal let minWidth: CGFloat?
    internal let idealWidth: CGFloat?
    internal let maxWidth: CGFloat?
    internal let minHeight: CGFloat?
    internal let idealHeight: CGFloat?
    internal let maxHeight: CGFloat?
    internal let alignment: Alignment
    public typealias Body = Never
    @usableFromInline
    nonisolated package init(
        minWidth: CGFloat? = nil, idealWidth: CGFloat? = nil, maxWidth: CGFloat? = nil, minHeight: CGFloat? = nil,
        idealHeight: CGFloat? = nil, maxHeight: CGFloat? = nil, alignment: Alignment
    ) {
        (self.minWidth, self.idealWidth, self.maxWidth) = (minWidth, idealWidth, maxWidth)
        (self.minHeight, self.idealHeight, self.maxHeight) = (minHeight, idealHeight, maxHeight)
        self.alignment = alignment
    }
    public static func _makeView(
        modifier: _GraphValue<_FlexFrameLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let frame = modifier.value
        let width = Limits(least: frame.minWidth, ideal: frame.idealWidth, most: frame.maxWidth)
        let height = Limits(least: frame.minHeight, ideal: frame.idealHeight, most: frame.maxHeight)
        return changing(inputs, body) { framed($0, width, height, frame.alignment) }
    }
}

extension View {
    @inlinable
    nonisolated public func edgesIgnoringSafeArea(_ edges: Edge.Set) -> some View {
        return modifier(_SafeAreaIgnoringLayout(edges: edges))
    }
    @inlinable
    nonisolated public func ignoresSafeArea(
        _ regions: SafeAreaRegions = .all, edges: Edge.Set = .all
    ) -> some View { return modifier(_SafeAreaRegionsIgnoringLayout(regions: regions, edges: edges)) }
}

// MARK: Looks

@frozen
nonisolated public struct _OpacityEffect: ViewModifier, Equatable {
    public var opacity: Double
    public typealias Body = Never
    @inlinable
    nonisolated public init(opacity: Double) { self.opacity = opacity }
    public static func _makeView(
        modifier: _GraphValue<_OpacityEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let opacity = CGFloat(modifier.value.opacity)
        return changing(inputs, body) { $0.looking { $0.opacity *= opacity } }
    }
}

// MARK: Calls that need nothing done here

extension View {
    /// An iPhone's own bars never lie over a game here.
    nonisolated public func statusBar(hidden: Bool) -> some View { return self }
    nonisolated public func persistentSystemOverlays(_ visibility: Visibility) -> some View { return self }
    nonisolated public func defersSystemGestures(on edges: Edge.Set) -> some View { return self }
    nonisolated public func navigationBarHidden(_ hidden: Bool) -> some View { return self }
}

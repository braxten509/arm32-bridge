// What tells a program of changes, and starts and stops its own work with a view.
//
// Used by programs' views, which hold these types themselves: their fields lie as on an iPhone.
// Uses `Updates.afterwards`, as the program only hears of a change once the screen shows it.
//
// Main parts, in order: coming and going, changed values, publishers, and tasks.

import Combine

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
        let isListed = inputs.around.isListed
        let tell = { [unowned node] in
            if let appear = modifier.value.appear {
                node.updates.afterwards(isListed ? .listedAppeared : .aloneAppeared) { appear() }
            }
        }
        let tellNow = { if isNew, !node.isAway { tell() } }
        node.cameBack = tell
        if isNew {
            let disappear = { [unowned node] in (node.kept["disappear"] as? Kept<(() -> Void)?>)?.value }
            node.wentAway = { [unowned node] in
                if let disappear = disappear() { node.updates.afterwards(.disappeared) { disappear() } }
            }
            node.atEnd { [unowned node] in if !node.isAway { disappear()?() } }
        }
        // One of a list is noted before those inside it, one alone after them.
        if isListed { tellNow() }
        let made = body(_Graph(), inputs)
        if !isListed { tellNow() }
        return made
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
        tellOfChange(to: modifier.value.value, inputs.node, isTellingFirst: false) { action($1) }
        return body(_Graph(), inputs)
    }
}

extension _ValueActionModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<_ValueActionModifier<Value>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let action = modifier.value.action
        tellOfChange(to: modifier.value.value, inputs.node, isTellingFirst: false) { action($1) }
        return body(_Graph(), inputs)
    }
}

/// Tells of each change of what a binding stands for.
@frozen
nonisolated public struct _BindingActionModifier<Value: Equatable>: ViewModifier {
    public var binding: Binding<Value>
    public var action: (Value) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(binding: Binding<Value>, action: @escaping (Value) -> Void) {
        (self.binding, self.action) = (binding, action)
    }

    public static func _makeView(
        modifier: _GraphValue<_BindingActionModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (binding, action) = (modifier.value.binding, modifier.value.action)
        let value = inputs.node.reading { binding.wrappedValue }
        tellOfChange(to: value, inputs.node, isTellingFirst: false) { action($1) }
        return body(_Graph(), inputs)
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
        tellOfChange(to: change.value, inputs.node, isTellingFirst: change.isTellingFirst, change.action)
        return body(_Graph(), inputs)
    }

    nonisolated static func _makeScene(
        modifier: _GraphValue<ChangeModifier<Value>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let change = modifier.value
        tellOfChange(to: change.value, inputs.node, isTellingFirst: change.isTellingFirst, change.action)
        return body(_Graph(), inputs)
    }
}

extension View {
    @inlinable
    @MainActor
    @preconcurrency
    public func _onBindingChange<Value: Equatable>(
        _ binding: Binding<Value>, perform action: @escaping (Value) -> Void
    ) -> some View { return modifier(_BindingActionModifier(binding: binding, action: action)) }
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

final class RunningViewTask {
    var task: Task<Void, Never>?
}

func stopTask(_ node: Node) {
    let state = node.kept.removeValue(forKey: "task") as? RunningViewTask
    state?.task?.cancel()
}

/// Starts work that goes on beside the screen, and stops it with its view.
func startViewTask(_ node: Node, _ work: @escaping () -> Task<Void, Never>) {
    let begin = { [weak node] in
        guard let node, node.kept["task"] == nil else { return }
        let state = RunningViewTask()
        node.kept["task"] = state
        node.updates.afterwards { [weak node, weak state] in
            guard let node, let state, !node.isGone, node.kept["task"] as? RunningViewTask === state else { return }
            state.task = work()
        }
    }
    node.cameBack = begin
    if node.wentAway == nil {
        let stop = { [unowned node] in stopTask(node) }
        node.wentAway = stop
        node.atEnd(stop)
    }
    if !node.isAway { begin() }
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
        startViewTask(inputs.node) { Task(priority: priority) { @MainActor in await action() } }
        return body(_Graph(), inputs)
    }
}

nonisolated public struct _TaskModifier2: ViewModifier {
    public typealias Body = Never
    private let priority: TaskPriority
    private let executor: (any TaskExecutor)?
    private let action: @isolated(any) () async -> Void

    @usableFromInline
    nonisolated internal init(
        name: String, executorPreference taskExecutor: (any TaskExecutor)?, priority: TaskPriority,
        action: sending @escaping @isolated(any) () async -> Void
    ) {
        self.priority = priority
        executor = taskExecutor
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<_TaskModifier2>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        nonisolated(unsafe) let action = modifier.value.action
        let priority = modifier.value.priority
        let executor = modifier.value.executor
        startViewTask(inputs.node) { Task(executorPreference: executor, priority: priority) { await action() } }
        return body(_Graph(), inputs)
    }
}

private nonisolated struct IdentifiedViewTask<Value: Equatable>: ViewModifier {
    let identity: Value
    let task: _TaskModifier2
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        if inputs.node.kept["task identity"] as? Value != Optional(value.identity) {
            stopTask(inputs.node)
            inputs.node.kept["task identity"] = value.identity
        }
        return _TaskModifier2._makeView(modifier: _GraphValue(value.task), inputs: inputs, body: body)
    }
}

extension View {
    nonisolated public func task(
        priority: TaskPriority = .userInitiated, _ action: @escaping @Sendable () async -> Void
    ) -> some View {
        return modifier(_TaskModifier(priority: priority, action: action))
    }

    nonisolated public func task<Value: Equatable>(
        id value: Value, priority: TaskPriority = .userInitiated, _ action: @escaping @Sendable () async -> Void
    ) -> some View {
        let task = _TaskModifier2(name: "", executorPreference: nil, priority: priority, action: action)
        return modifier(IdentifiedViewTask(identity: value, task: task))
    }

    nonisolated public func task(
        name: String? = nil, executorPreference taskExecutor: any TaskExecutor,
        priority: TaskPriority = .userInitiated, file: String = #fileID, line: Int = #line,
        action: sending @escaping @isolated(any) () async -> Void
    ) -> some View {
        return modifier(_TaskModifier2(
            name: name ?? "\(file):\(line)", executorPreference: taskExecutor, priority: priority, action: action))
    }

    nonisolated public func task<Value: Equatable>(
        id: Value, name: String? = nil, executorPreference taskExecutor: any TaskExecutor,
        priority: TaskPriority = .userInitiated, file: String = #fileID, line: Int = #line,
        _ action: sending @escaping @isolated(any) () async -> Void
    ) -> some View {
        let task = _TaskModifier2(
            name: name ?? "\(file):\(line)", executorPreference: taskExecutor, priority: priority, action: action)
        return modifier(IdentifiedViewTask(identity: id, task: task))
    }
}

// Starts a new view task when its input changes.
//
// Used by view tasks with an identifier.
// Uses the view's lifetime hooks to cancel work on change or removal.
//
// Main parts, in order: task identity, the plain task, and the named task.

private func startValueTask<Value: Equatable>(
    _ value: Value, node: Node, work: @escaping () -> Task<Void, Never>
) {
    if (node.kept["task value"] as? Kept<Value>)?.value != value {
        stopTask(node)
        node.kept["task value"] = Kept(value: value)
    }
    startViewTask(node, work)
}

@frozen
nonisolated public struct _TaskValueModifier<Value: Equatable>: ViewModifier {
    nonisolated public var action: @Sendable () async -> Void
    public var priority: TaskPriority
    public var value: Value
    public typealias Body = Never

    nonisolated public init(value: Value, priority: TaskPriority, action: @escaping @Sendable () async -> Void) {
        (self.action, self.priority, self.value) = (action, priority, value)
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let task = modifier.value
        startValueTask(task.value, node: inputs.node) {
            Task(priority: task.priority) { @MainActor in await task.action() }
        }
        return body(_Graph(), inputs)
    }

    public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    public static func _viewListCount(inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?) -> Int? {
        return body(inputs)
    }
}

nonisolated public struct _TaskValueModifier2<ID: Equatable>: ViewModifier {
    private let id: ID
    private let executor: (any TaskExecutor)?
    private let priority: TaskPriority
    private let action: @isolated(any) () async -> Void
    public typealias Body = Never

    @usableFromInline
    nonisolated internal init(
        id: ID, name: String, executorPreference taskExecutor: (any TaskExecutor)?, priority: TaskPriority,
        action: sending @escaping @isolated(any) () async -> Void
    ) {
        self.id = id
        self.executor = taskExecutor
        self.priority = priority
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let task = modifier.value
        nonisolated(unsafe) let action = task.action
        startValueTask(task.id, node: inputs.node) {
            Task(executorPreference: task.executor, priority: task.priority) { await action() }
        }
        return body(_Graph(), inputs)
    }

    public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    public static func _viewListCount(inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?) -> Int? {
        return body(inputs)
    }
}

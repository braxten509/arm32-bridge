// Runs a program's waiting work each time a value changes.
//
// Used by the newer change handlers that programs build directly.
// Uses the node's kept values and Swift tasks.
//
// Main parts, in order: the running task and the modifier.

private final class RunningChange {
    var task: Task<Void, Never>?
}

nonisolated public struct _AsyncValueActionModifier<V: Equatable>: ViewModifier, _GraphInputsModifier {
    public typealias Body = Never
    private let value: V
    private let initial: Bool
    private let taskName: String?
    private let taskPriority: TaskPriority
    private let action: nonisolated(nonsending) (V, V, Bool) async -> Void

    @usableFromInline
    nonisolated internal init(
        value: V, initial: Bool, taskName: String?, taskPriority: TaskPriority,
        action: nonisolated(nonsending) @escaping (V, V, Bool) async -> Void
    ) {
        self.value = value
        self.initial = initial
        self.taskName = taskName
        self.taskPriority = taskPriority
        self.action = action
    }

    public static func _makeInputs(modifier: _GraphValue<_AsyncValueActionModifier<V>>, inputs: inout _GraphInputs) {
        guard let node = inputs.node else { return }
        let change = modifier.value
        let last = node.kept["value"] as? Kept<V>
        node.kept["value"] = Kept(value: change.value)
        guard last.map({ $0.value != change.value }) ?? change.initial else { return }

        let running: RunningChange
        if let kept = node.kept["running change"] as? RunningChange {
            running = kept
        } else {
            running = RunningChange()
            node.kept["running change"] = running
            node.atEnd { [running] in running.task?.cancel() }
        }
        nonisolated(unsafe) let action = change.action
        nonisolated(unsafe) let old = last?.value ?? change.value
        nonisolated(unsafe) let new = change.value
        let isFirst = last == nil
        let priority = change.taskPriority
        node.updates.afterwards(.changed) { [weak node] in
            guard let node, !node.isGone else { return }
            running.task?.cancel()
            running.task = Task(priority: priority) { @MainActor in await action(old, new, isFirst) }
        }
    }
}

extension _AsyncValueActionModifier: @unchecked Sendable {}
extension _AsyncValueActionModifier: _SceneModifier {}

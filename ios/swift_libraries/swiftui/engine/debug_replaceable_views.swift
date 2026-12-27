// Makes the current result of a view that a debugger can replace.
//
// Used by programs built with view replacement enabled.
// Uses the ordinary view engine for the erased view.
//
// Main parts, in order: kept view and view entry points.

@usableFromInline
internal class DebugReplaceableViewStorageBase {
    let view: AnyView

    init<Content: View>(_ content: Content) {
        view = AnyView(content)
    }
}

nonisolated public struct DebugReplaceableView: View {
    private let storage: DebugReplaceableViewStorageBase
    public typealias Body = Never

    nonisolated public init<Content: View>(erasing view: Content) {
        self.init(_erasing: view)
    }

    @usableFromInline
    nonisolated internal init<Content: View>(_erasing view: Content) {
        storage = DebugReplaceableViewStorageBase(view)
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return AnyView._makeView(view: _GraphValue(view.value.storage.view), inputs: inputs)
    }

    public static func _makeViewList(view: _GraphValue<Self>, inputs: _ViewListInputs) -> _ViewListOutputs {
        return AnyView._makeViewList(view: _GraphValue(view.value.storage.view), inputs: inputs)
    }

    public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

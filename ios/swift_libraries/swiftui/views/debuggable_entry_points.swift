// The entry points that programs built for debugging call by their own names.
//
// Used by programs' compiled code.
// Uses the same view and modifier makers as every other program.
//
// Main parts, in order: views, modifiers, layouts, and single types.

extension View {
    nonisolated public static func makeDebuggableView(
        view: _GraphValue<Self>, inputs: _ViewInputs
    ) -> _ViewOutputs { return _makeView(view: view, inputs: inputs) }

    nonisolated public static func mapKitMakeDebuggableView(
        view: _GraphValue<Self>, inputs: _ViewInputs
    ) -> _ViewOutputs { return _makeView(view: view, inputs: inputs) }

    nonisolated public static func makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _makeViewList(view: view, inputs: inputs) }

    nonisolated public static func makeDebuggableViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _makeViewList(view: view, inputs: inputs) }
}

extension ViewModifier {
    nonisolated public static func makeDebuggableView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return _makeView(modifier: modifier, inputs: inputs, body: body) }

    nonisolated public static func makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs { return _makeViewList(modifier: modifier, inputs: inputs, body: body) }

    nonisolated public static func makeDebuggableViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs { return _makeViewList(modifier: modifier, inputs: inputs, body: body) }

    nonisolated public static func makeMultiViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs { return _makeViewList(modifier: modifier, inputs: inputs, body: body) }
}

extension Layout {
    nonisolated public static func makeLayoutView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs { return _makeLayoutView(root: root, inputs: inputs, body: body) }
}

extension Never {
    /// No value of this type exists, so no shape can be drawn with it.
    nonisolated public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, Never>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        switch view.value.style {}
    }
}

extension _ConditionalContent where TrueContent: View, FalseContent: View {
    nonisolated public static var canTransition: Bool { return true }
}

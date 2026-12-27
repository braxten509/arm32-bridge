// Builds lists of views through the entry points called by compiled programs.
//
// Used by views that can appear in a list.
// Uses the same view makers as the ordinary view path.
//
// Main parts, in order: lists with known counts, dynamic lists, and single views.

extension Never {
    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return 0 }
}

extension EmptyView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return 0
    }
}

extension Optional where Wrapped: View {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Wrapped._viewListCount(inputs: inputs) == 0 ? 0 : nil
    }
}

extension Group where Content: View {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Content._viewListCount(inputs: inputs)
    }
}

extension _ConditionalContent where TrueContent: View, FalseContent: View {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        let first = TrueContent._viewListCount(inputs: inputs)
        let second = FalseContent._viewListCount(inputs: inputs)
        return first == second ? first : nil
    }
}

extension TupleView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        if let only = Views.self as? any View.Type { return only._viewListCount(inputs: inputs) }
        var total = 0
        for field in fields(of: Views.self) {
            guard let view = field.type as? any View.Type,
                let count = view._viewListCount(inputs: inputs) else { return nil }
            total += count
        }
        return total
    }
}

extension TupleContent where repeat each Content: View {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        var total = 0
        for part in repeat (each Content).self {
            guard let count = part._viewListCount(inputs: inputs) else { return nil }
            total += count
        }
        return total
    }
}

extension ForEach where Content: View {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension AnyView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension IDView {
    nonisolated package static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated package static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Content._viewListCount(inputs: inputs)
    }
}

extension PlaceholderContentView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return 1
    }
}

extension PrimitiveButtonStyleConfiguration.Label {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return 1
    }
}

extension SubscriptionView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Content._viewListCount(inputs: inputs)
    }
}

extension Subview {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension SubviewsCollection {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension SubviewsCollectionSlice {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension _VariadicView_Children {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return nil
    }
}

extension Image {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension Text {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension PresentedWindowContent {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension _AnimationView {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Content._viewListCount(inputs: inputs)
    }
}

extension _ViewModifier_Content {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }
}

extension _ViewModifier_Content {
    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

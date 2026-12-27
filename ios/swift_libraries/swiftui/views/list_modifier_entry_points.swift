// Applies modifiers through their view list entry points.
//
// Used by compiled programs that build lists through modifiers.
// Uses the ordinary modifier path to keep each view's traits and settings.
//
// Main parts, in order: identity and trait modifiers, grid modifiers, and actions.

extension EmptyModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _TraitWritingModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _ConditionalTraitWritingModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _TagTraitWritingModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _ContainerValueWritingModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _PreferenceWritingModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _GridAlignmentModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _GridAnchorModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _GridCellSizeModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _GridUnsizedAxesModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _AnimationModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _AppearanceActionModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _BindingActionModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _ValueActionModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

extension _TaskModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _TaskModifier2 {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

// The list styles made for other devices, shown the way a phone shows a list.
//
// Used by programs that share their list code across Apple's devices.
// Uses the same list as the other styles.
//
// Main parts, in order: bordered, carousel and elliptical lists, and their short names.

public struct BorderedListStyle: ListStyle {
    public init() {}
    public init(alternatesRowBackgrounds: Bool) {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeList(value.value.content, value.value.selection, .plain, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct CarouselListStyle: ListStyle {
    public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeList(value.value.content, value.value.selection, .insetGrouped, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct EllipticalListStyle: ListStyle {
    public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeList(value.value.content, value.value.selection, .insetGrouped, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension ListStyle where Self == BorderedListStyle {
    public static var bordered: BorderedListStyle { return BorderedListStyle() }
    public static func bordered(alternatesRowBackgrounds: Bool) -> BorderedListStyle {
        return BorderedListStyle(alternatesRowBackgrounds: alternatesRowBackgrounds)
    }
}

extension ListStyle where Self == CarouselListStyle {
    public static var carousel: CarouselListStyle { return CarouselListStyle() }
}

extension ListStyle where Self == EllipticalListStyle {
    public static var elliptical: EllipticalListStyle { return EllipticalListStyle() }
}

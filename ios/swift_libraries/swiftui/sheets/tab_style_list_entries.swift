// The list entry points that each built-in tab style must have itself.
//
// Used by programs' compiled code, which names them on the style's own type.
// Uses each style's own way to show the tabs.
//
// Main parts, in order: the shared entry, then the styles.

private func tabStyleList<Style: TabViewStyle, Selection: Hashable>(
    _ value: _GraphValue<_TabViewValue<Style, Selection>>, _ inputs: _ViewListInputs
) -> _ViewListOutputs {
    return _ViewListOutputs(made: Style._makeView(value: value, inputs: inputs.inputs))
}

extension DefaultTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<DefaultTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension SidebarAdaptableTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<SidebarAdaptableTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension TabBarOnlyTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<TabBarOnlyTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension PageTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<PageTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension CarouselTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<CarouselTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension GroupedTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<GroupedTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

extension VerticalPageTabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<VerticalPageTabViewStyle, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return tabStyleList(value, inputs) }
}

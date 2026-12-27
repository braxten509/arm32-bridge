// Chooses how the rows and sections of a list are shown.
//
// Used by List and by programs choosing a style.
// Uses the same scrolled rows for each built-in style.
//
// Main parts, in order: style protocol, styles, and style settings.

import CoreGraphics

public protocol ListStyle {
    static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs

    static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs
}

public struct _ListValue<Style: ListStyle, SelectionValue: Hashable> {
    let content: AnyView
    let selection: ListSelection<SelectionValue>
}

extension ListStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }

    func show<SelectionValue: Hashable>(
        _ content: AnyView, _ selection: ListSelection<SelectionValue>, _ inputs: _ViewInputs
    ) -> _ViewOutputs {
        return Self._makeView(value: _GraphValue(_ListValue(content: content, selection: selection)), inputs: inputs)
    }
}

enum ListAppearance: Equatable {
    case plain
    case grouped
    case inset
    case insetGrouped
    case sidebar

    var isGrouped: Bool { self == .grouped || self == .insetGrouped || self == .sidebar }
    var isInset: Bool { self == .inset || self == .insetGrouped || self == .sidebar }
    var sectionGap: CGFloat { isGrouped ? 20 : 0 }
    var outerInset: CGFloat { isInset ? (self == .sidebar ? 8 : 20) : 0 }
}

private struct ListStyleKey: EnvironmentKey { static let defaultValue: any ListStyle = DefaultListStyle() }

extension EnvironmentValues {
    var currentListStyle: any ListStyle { self[ListStyleKey.self] }
}

extension View {
    nonisolated public func listStyle<Style: ListStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<ListStyleKey>()], style as any ListStyle)
    }
}

public enum SidebarRowSize: Hashable, Sendable {
    case small
    case medium
    case large
}

private struct SidebarRowSizeKey: EnvironmentKey { static let defaultValue = SidebarRowSize.medium }

extension EnvironmentValues {
    public var sidebarRowSize: SidebarRowSize {
        get { self[SidebarRowSizeKey.self] }
        set { self[SidebarRowSizeKey.self] = newValue }
    }
}

public struct DefaultListStyle: ListStyle {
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

public struct PlainListStyle: ListStyle {
    public init() {}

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

public struct GroupedListStyle: ListStyle {
    private var sectionInset: EdgeInsets?
    public init() {}

    public static func _sectionInset(_ sectionInset: EdgeInsets) -> GroupedListStyle {
        var style = GroupedListStyle()
        style.sectionInset = sectionInset
        return style
    }

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        var content = value.value.content
        // The static call has no style to ask, so the one that was chosen is read from the settings.
        if let inset = (inputs.environment.currentListStyle as? GroupedListStyle)?.sectionInset {
            content = AnyView(
                content.listSectionMargins(.top, inset.top).listSectionMargins(.leading, inset.leading)
                    .listSectionMargins(.bottom, inset.bottom).listSectionMargins(.trailing, inset.trailing))
        }
        return makeList(content, value.value.selection, .grouped, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct InsetListStyle: ListStyle {
    public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeList(value.value.content, value.value.selection, .inset, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct InsetGroupedListStyle: ListStyle {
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

public struct SidebarListStyle: ListStyle {
    public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeList(value.value.content, value.value.selection, .sidebar, inputs)
    }

    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_ListValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct __UniversalListStyle: ListStyle {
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

extension ListStyle where Self == DefaultListStyle {
    public static var automatic: DefaultListStyle { DefaultListStyle() }
}

extension ListStyle where Self == PlainListStyle {
    public static var plain: PlainListStyle { PlainListStyle() }
}

extension ListStyle where Self == GroupedListStyle {
    public static var grouped: GroupedListStyle { GroupedListStyle() }
}

extension ListStyle where Self == InsetListStyle {
    public static var inset: InsetListStyle { InsetListStyle() }
}

extension ListStyle where Self == InsetGroupedListStyle {
    public static var insetGrouped: InsetGroupedListStyle { InsetGroupedListStyle() }
}

extension ListStyle where Self == SidebarListStyle {
    public static var sidebar: SidebarListStyle { SidebarListStyle() }
}

// Chooses whether tabs are shown as a bar or a row of pages.
//
// Used by TabView and style modifiers.
// Uses UIKit tab and page containers.
//
// Main parts, in order: style dispatch, tab styles, and page indicator styles.

import CoreGraphics

public struct _TabViewValue<Style: TabViewStyle, SelectionValue: Hashable> {
    let style: Style
    let selection: Binding<SelectionValue>?
    let content: AnyView
}

@preconcurrency @MainActor
public protocol TabViewStyle {
    nonisolated static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs

    nonisolated static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs
}

extension TabViewStyle {
    nonisolated public static func _makeViewList<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

protocol InstalledTabStyle {
    func make<Selection: Hashable>(_ selection: Binding<Selection>?, _ content: AnyView, _ inputs: _ViewInputs)
        -> _ViewOutputs
}

nonisolated struct TabStyleInstallation<Style: TabViewStyle>: InstalledTabStyle {
    let style: Style

    func make<Selection: Hashable>(_ selection: Binding<Selection>?, _ content: AnyView, _ inputs: _ViewInputs)
        -> _ViewOutputs
    {
        return Style._makeView(
            value: _GraphValue(_TabViewValue(style: style, selection: selection, content: content)), inputs: inputs)
    }
}

struct TabStyleKey: EnvironmentKey {
    static let defaultValue: any InstalledTabStyle = TabStyleInstallation(style: DefaultTabViewStyle())
}

enum TabDisplayStyle: Equatable {
    case bar, sidebar, pages(PageTabViewStyle.IndexDisplayMode, vertical: Bool)
}

nonisolated public struct DefaultTabViewStyle: TabViewStyle {
    nonisolated public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .bar)
    }
}

nonisolated public struct SidebarAdaptableTabViewStyle: TabViewStyle {
    nonisolated public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .sidebar)
    }
}

nonisolated public struct TabBarOnlyTabViewStyle: TabViewStyle {
    nonisolated public init() {}

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .bar)
    }
}

nonisolated public struct PageTabViewStyle: TabViewStyle {
    public struct IndexDisplayMode: Equatable, Sendable {
        let value: Int
        public static let automatic = Self(value: 0)
        public static let always = Self(value: 1)
        public static let never = Self(value: 2)
    }

    let indexDisplayMode: IndexDisplayMode
    nonisolated public init(indexDisplayMode: IndexDisplayMode = .automatic) {
        self.indexDisplayMode = indexDisplayMode
    }

    nonisolated public static func _makeView<SelectionValue: Hashable>(
        value: _GraphValue<_TabViewValue<Self, SelectionValue>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeTabContainer(value.value, inputs, style: .pages(value.value.style.indexDisplayMode, vertical: false))
    }
}

extension TabViewStyle where Self == DefaultTabViewStyle {
    public static var automatic: Self { return Self() }
}

extension TabViewStyle where Self == TabBarOnlyTabViewStyle {
    public static var tabBarOnly: Self { return Self() }
}

extension TabViewStyle where Self == SidebarAdaptableTabViewStyle {
    public static var sidebarAdaptable: Self { return Self() }
}

extension TabViewStyle where Self == PageTabViewStyle {
    public static var page: Self { return Self() }
    public static func page(indexDisplayMode: PageTabViewStyle.IndexDisplayMode) -> Self {
        return Self(indexDisplayMode: indexDisplayMode)
    }
}

public struct _IndexViewStyleConfiguration {
    let pageCount: Int
    let currentPage: Int
}

public protocol IndexViewStyle {
    typealias _Configuration = _IndexViewStyleConfiguration
    associatedtype _Body: View
    @ViewBuilder func _makeBody(configuration: _Configuration) -> _Body
}

public struct PageIndexViewStyle: IndexViewStyle {
    public struct BackgroundDisplayMode: Equatable, Sendable {
        let value: Int
        public static let automatic = Self(value: 0)
        public static let interactive = Self(value: 1)
        public static let always = Self(value: 2)
        public static let never = Self(value: 3)
    }

    let backgroundDisplayMode: BackgroundDisplayMode

    public init(backgroundDisplayMode: BackgroundDisplayMode = .automatic) {
        self.backgroundDisplayMode = backgroundDisplayMode
    }

    public func _makeBody(configuration: _IndexViewStyleConfiguration) -> some View {
        return PageIndicator(
            count: configuration.pageCount, selected: configuration.currentPage, background: backgroundDisplayMode)
    }
}

struct PageIndexStyleKey: EnvironmentKey {
    static let defaultValue: any IndexViewStyle = PageIndexViewStyle()
}

extension View {
    nonisolated public func tabViewStyle<Style: TabViewStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<TabStyleKey>()], TabStyleInstallation(style: style))
    }

    nonisolated public func indexViewStyle<Style: IndexViewStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<PageIndexStyleKey>()], style)
    }
}

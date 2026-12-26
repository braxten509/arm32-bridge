// Defines where tabs appear and remembers user choices.
//
// Used by tab builders and the tab container.
// Uses Codable storage for tab order and visibility.
//
// Main parts, in order: tab settings, customization, and environment values.

import Foundation

public struct AdaptableTabBarPlacement: Hashable, Sendable {
    let value: Int
    public static let automatic = Self(value: 0)
    public static let sidebar = Self(value: 1)
    public static let tabBar = Self(value: 2)
}

public struct TabBarPlacement: Hashable, Sendable {
    let value: Int
    public static let bottomBar = Self(value: 0)
    public static let topBar = Self(value: 1)
    public static let sidebar = Self(value: 2)
    public static let pageIndicator = Self(value: 3)
    public static let ornament = Self(value: 4)
}

public struct TabPlacement: Hashable, Sendable {
    let value: Int
    public static let automatic = Self(value: 0)
    public static let pinned = Self(value: 1)
    public static let sidebarOnly = Self(value: 2)
}

public struct TabRole: Hashable, Sendable {
    let value: Int
    public static var search: Self { return Self(value: 1) }
    public static var prominent: Self { return Self(value: 2) }
}

public struct TabSectionExpansion: Hashable, Sendable {
    let value: Int
    public static let automatic = Self(value: 0)
    public static let collapsed = Self(value: 1)
    public static let expanded = Self(value: 2)
}

public struct TabBarMinimizeBehavior: Hashable, Sendable {
    let value: Int
    public static let automatic = Self(value: 0)
    public static let never = Self(value: 1)
    public static let onScrollDown = Self(value: 2)
    public static let onScrollUp = Self(value: 3)
}

public struct TabCustomizationBehavior: Equatable, Sendable {
    let value: Int
    public static var automatic: Self { return Self(value: 0) }
    public static var disabled: Self { return Self(value: 1) }
    public static var reorderable: Self { return Self(value: 2) }
}

public enum TabViewBottomAccessoryPlacement: Hashable, Sendable {
    case expanded, inline
}

public struct TabViewCustomization: Equatable, Sendable, Codable {
    public struct TabCustomization: Equatable, Sendable, Codable {
        private var sidebar: Int?
        private var bar: Int?

        public var sidebarVisibility: Visibility {
            get { return Self.visibility(sidebar) }
            set { sidebar = Self.number(newValue) }
        }

        public var tabBarVisibility: Visibility { return Self.visibility(bar) }

        private static func visibility(_ code: Int?) -> Visibility {
            switch code {
            case 1: return .visible
            case 2: return .hidden
            default: return .automatic
            }
        }

        private static func number(_ visibility: Visibility) -> Int? {
            switch visibility {
            case .visible: return 1
            case .hidden: return 2
            case .automatic: return nil
            }
        }
    }

    public struct SectionCustomization: Equatable, Sendable, Codable {
        public private(set) var tabOrder: [String]?
        public mutating func resetTabOrder() { tabOrder = nil }
    }

    private var tabs: [String: TabCustomization] = [:]
    private var sections: [String: SectionCustomization] = [:]

    public init() {}

    public subscript(tab id: String) -> TabCustomization {
        get { return tabs[id] ?? TabCustomization() }
        set { tabs[id] = newValue }
    }

    public subscript(section id: String) -> SectionCustomization {
        get { return sections[id] ?? SectionCustomization() }
        set { sections[id] = newValue }
    }

    public subscript(sectionID id: String) -> [String]? { return self[section: id].tabOrder }

    public subscript(sidebarVisibility id: String) -> Visibility {
        get { return self[tab: id].sidebarVisibility }
        set { self[tab: id].sidebarVisibility = newValue }
    }

    public mutating func resetVisibility() { tabs.removeAll() }
    public mutating func resetSectionOrder() { sections.removeAll() }
    public mutating func resetSectionOrder(for sectionID: String) { sections[sectionID] = nil }
}

struct TabPlacementKey: EnvironmentKey { static let defaultValue: TabBarPlacement? = nil }
struct TabSectionShowingKey: EnvironmentKey { static let defaultValue = false }
struct TabSidebarAvailableKey: EnvironmentKey { static let defaultValue = false }
struct TabAccessoryPlacementKey: EnvironmentKey {
    static let defaultValue: TabViewBottomAccessoryPlacement? = nil
}
struct PreferredTabPlacementKey: EnvironmentKey { static let defaultValue = AdaptableTabBarPlacement.automatic }
struct TabMinimizeKey: EnvironmentKey { static let defaultValue = TabBarMinimizeBehavior.automatic }
struct TabCustomizationKey: EnvironmentKey { static let defaultValue: Binding<TabViewCustomization>? = nil }
struct TabAccessoryKey: EnvironmentKey { static let defaultValue: AnyView? = nil }
struct TabSidebarHeaderKey: EnvironmentKey { static let defaultValue: AnyView? = nil }
struct TabSidebarFooterKey: EnvironmentKey { static let defaultValue: AnyView? = nil }
struct TabSidebarBottomKey: EnvironmentKey { static let defaultValue: AnyView? = nil }

extension EnvironmentValues {
    public var tabBarPlacement: TabBarPlacement? { return self[TabPlacementKey.self] }
    public var isTabBarShowingSections: Bool { return self[TabSectionShowingKey.self] }
    public var isTabViewSidebarAvailable: Bool { return self[TabSidebarAvailableKey.self] }
    public var tabViewBottomAccessoryPlacement: TabViewBottomAccessoryPlacement? {
        return self[TabAccessoryPlacementKey.self]
    }
}

extension View {
    nonisolated public func defaultAdaptableTabBarPlacement(
        _ defaultPlacement: AdaptableTabBarPlacement = .automatic
    ) -> some View {
        return environment(\.[setting: SettingKind<PreferredTabPlacementKey>()], defaultPlacement)
    }

    nonisolated public func defaultTabBarPlacement(_ defaultPlacement: AdaptableTabBarPlacement) -> some View {
        return defaultAdaptableTabBarPlacement(defaultPlacement)
    }

    nonisolated public func tabBarMinimizeBehavior(_ behavior: TabBarMinimizeBehavior) -> some View {
        return environment(\.[setting: SettingKind<TabMinimizeKey>()], behavior)
    }

    nonisolated public func tabViewCustomization(_ customization: Binding<TabViewCustomization>?) -> some View {
        return environment(\.[setting: SettingKind<TabCustomizationKey>()], customization)
    }

    nonisolated public func tabViewBottomAccessory<Content: View>(
        @ViewBuilder content: () -> Content
    ) -> some View {
        return tabViewBottomAccessory(isEnabled: true, content: content)
    }

    nonisolated public func tabViewBottomAccessory<Content: View>(
        isEnabled: Bool, @ViewBuilder content: () -> Content
    ) -> some View {
        return environment(\.[setting: SettingKind<TabAccessoryKey>()], isEnabled ? AnyView(content()) : nil)
    }

    nonisolated public func tabViewSidebarHeader<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return environment(\.[setting: SettingKind<TabSidebarHeaderKey>()], AnyView(content()))
    }

    nonisolated public func tabViewSidebarFooter<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return environment(\.[setting: SettingKind<TabSidebarFooterKey>()], AnyView(content()))
    }

    nonisolated public func tabViewSidebarBottomBar<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return environment(\.[setting: SettingKind<TabSidebarBottomKey>()], AnyView(content()))
    }
}

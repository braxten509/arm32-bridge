// Names the places and choices available for navigation bars and search.
//
// Used by toolbar items and view modifiers.
// Uses small value types so the choices can travel with a view.
//
// Main parts, in order: toolbar and search choices, customization options, and spacer sizes.

public struct ContentToolbarPlacement: Hashable, Sendable {
    let key: String
    public static let tabViewSidebar = Self(key: "tabViewSidebar")
}

public struct ToolbarContainerBehavior: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let local = Self(key: "local")
}

public struct ToolbarDefaultItemKind: Hashable, Sendable {
    let key: String
    public static let search = Self(key: "search")
    public static let sidebarToggle = Self(key: "sidebarToggle")
    public static let title = Self(key: "title")
}

public struct ToolbarItemAxisBehavior: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let horizontalOnly = Self(key: "horizontalOnly")
    public static let verticalPreferred = Self(key: "verticalPreferred")
}

public struct ToolbarItemPlacement: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let bottomBar = Self(key: "bottomBar")
    public static let cancellationAction = Self(key: "cancellationAction")
    public static let confirmationAction = Self(key: "confirmationAction")
    public static let destructiveAction = Self(key: "destructiveAction")
    public static let keyboard = Self(key: "keyboard")
    public static let largeSubtitle = Self(key: "largeSubtitle")
    public static let largeTitle = Self(key: "largeTitle")
    public static let navigation = Self(key: "navigation")
    public static let navigationBarLeading = Self(key: "navigationBarLeading")
    public static let navigationBarTrailing = Self(key: "navigationBarTrailing")
    public static let primaryAction = Self(key: "primaryAction")
    public static let principal = Self(key: "principal")
    public static let secondaryAction = Self(key: "secondaryAction")
    public static let status = Self(key: "status")
    public static let subtitle = Self(key: "subtitle")
    public static var topBarLeading: Self { return Self(key: "navigationBarLeading") }
    public static let topBarPinnedTrailing = Self(key: "topBarPinnedTrailing")
    public static var topBarTrailing: Self { return Self(key: "navigationBarTrailing") }
    public static var _title: Self { return Self(key: "title") }
    public static var title: Self { return .principal }
    public static let bottomOrnament = Self(key: "bottomOrnament")
}

public struct ToolbarMinimizationBehavior: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static let never = Self(key: "never")
    public static let onScrollDown = Self(key: "onScrollDown")
    public static let onScrollUp = Self(key: "onScrollUp")
}

public struct ToolbarMinimizationRestoration: Hashable, Sendable {
    let key: String
    public static let atScrollEdge = Self(key: "atScrollEdge")
    public static let automatic = Self(key: "automatic")
}

public struct ToolbarMinimizationSafeAreaAdjustment: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let disabled = Self(key: "disabled")
    public static let enabled = Self(key: "enabled")
}

public struct ToolbarPlacement: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var bottomBar: Self { return Self(key: "bottomBar") }
    public static var navigationBar: Self { return Self(key: "navigationBar") }
    public static var statusBar: Self { return Self(key: "statusBar") }
    public static var tabBar: Self { return Self(key: "tabBar") }
    public static var windowToolbar: Self { return Self(key: "windowToolbar") }
    public static var bottomOrnament: Self { return Self(key: "bottomOrnament") }
}

public struct ToolbarRole: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var browser: Self { return Self(key: "browser") }
    public static var editor: Self { return Self(key: "editor") }
    public static var navigationStack: Self { return Self(key: "navigationStack") }
}

public struct ToolbarTitleAlignment: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let center = Self(key: "center")
    public static let leading = Self(key: "leading")
}

public struct ToolbarTitleDisplayMode: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var inline: Self { return Self(key: "inline") }
    public static var inlineLarge: Self { return Self(key: "inlineLarge") }
    public static var large: Self { return Self(key: "large") }
}

public struct ToolbarVerticalBehavior: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let disabled = Self(key: "disabled")
}

public struct ToolbarVerticalCompressionBehavior: Hashable, Sendable {
    let key: String
    public static let automatic = Self(key: "automatic")
    public static let prefersTabBar = Self(key: "prefersTabBar")
    public static let prefersToolbarItems = Self(key: "prefersToolbarItems")
}

public struct ToolbarCustomizationBehavior: Hashable, Sendable {
    let key: String
    public static var `default`: Self { return Self(key: "default") }
    public static var disabled: Self { return Self(key: "disabled") }
    public static var reorderable: Self { return Self(key: "reorderable") }
}

public struct SearchToolbarBehavior: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var minimize: Self { return Self(key: "minimize") }
}

public struct TabSearchActivation: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var searchTabSelection: Self { return Self(key: "searchTabSelection") }
}

public struct SearchPresentationToolbarBehavior: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var avoidHidingContent: Self { return Self(key: "avoidHidingContent") }
}

public struct SearchScopeActivation: Hashable, Sendable {
    let key: String
    public static var automatic: Self { return Self(key: "automatic") }
    public static var onSearchPresentation: Self { return Self(key: "onSearchPresentation") }
    public static var onTextEntry: Self { return Self(key: "onTextEntry") }
}

public struct ToolbarCustomizationOptions: OptionSet, Sendable {
    public var rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static var alwaysAvailable: Self { return Self(rawValue: 1) }
}

public struct ToolbarItemVisibilityPriority: Comparable, Hashable, Sendable {
    private let value: Int
    private init(_ value: Int) { self.value = value }
    public static var automatic: Self { return Self(0) }
    public static var low: Self { return Self(-100) }
    public static var high: Self { return Self(100) }

    public init(higherThan priority: Self) {
        value = priority.value == Int.max ? Int.max : priority.value + 1
    }

    public init(lowerThan priority: Self) {
        value = priority.value == Int.min ? Int.min : priority.value - 1
    }

    public static func < (left: Self, right: Self) -> Bool { return left.value < right.value }
}

public struct SpacerSizing: Sendable {
    let expands: Bool
    public static let flexible = Self(expands: true)
    public static let fixed = Self(expands: false)
}

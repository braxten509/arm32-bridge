// Chooses the visible columns when a split view fits only one page at a time.
//
// Used by navigation split views and their links.
// Uses the same navigation stack that a single column uses.
//
// Main parts, in order: column values, compact columns, styles, and split views.

import CoreGraphics

public struct NavigationSplitViewColumn: Hashable, Sendable {
    let number: Int
    public static var sidebar: Self { return Self(number: 0) }
    public static var content: Self { return Self(number: 1) }
    public static var detail: Self { return Self(number: 2) }
}

public struct NavigationSplitViewVisibility: Codable, Equatable, Sendable {
    private let value: String
    public static var automatic: Self { return Self(value: "automatic") }
    public static var all: Self { return Self(value: "all") }
    public static var doubleColumn: Self { return Self(value: "doubleColumn") }
    public static var detailOnly: Self { return Self(value: "detailOnly") }

    private init(value: String) { self.value = value }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.singleValueContainer()
        let value = try container.decode(String.self)
        guard ["automatic", "all", "doubleColumn", "detailOnly"].contains(value) else {
            throw DecodingError.dataCorruptedError(in: container, debugDescription: "Unknown column visibility")
        }
        self.value = value
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(value)
    }
}

public struct NavigationSplitViewExtraWidePrimaryColumnTraitKey: _ViewTraitKey {
    public static var defaultValue: Bool { return false }
}

struct CompactNavigationColumns {
    let sidebar: AnyView
    let content: AnyView?
    let detail: AnyView
    let visibility: Binding<NavigationSplitViewVisibility>?
    let preferred: Binding<NavigationSplitViewColumn>?
    let local: Binding<NavigationSplitViewColumn>

    func view(_ column: NavigationSplitViewColumn) -> AnyView? {
        switch column {
        case .sidebar: return sidebar
        case .content: return content
        default: return detail
        }
    }

    func visibleColumns() -> [NavigationSplitViewColumn] {
        let column = preferred?.wrappedValue ?? local.wrappedValue
        if preferred == nil, visibility?.wrappedValue == .detailOnly { return [.detail] }
        let ordered: [NavigationSplitViewColumn] = content == nil ? [.sidebar, .detail] : [.sidebar, .content, .detail]
        let selected = column == .content && content == nil ? .detail : column
        return ordered.filter { $0.number <= selected.number }
    }

    func select(_ column: NavigationSplitViewColumn) {
        local.wrappedValue = column
        preferred?.wrappedValue = column
    }

    func advance(from column: NavigationSplitViewColumn) -> Bool {
        guard column != .detail else { return false }
        select(column == .sidebar && content != nil ? .content : .detail)
        return true
    }
}

@preconcurrency @MainActor
public protocol NavigationSplitViewStyle {
    associatedtype Body: View
    typealias Configuration = NavigationSplitViewStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct NavigationSplitViewStyleConfiguration {
    let stack: NavigationStackContent
}

@preconcurrency @MainActor
public struct AutomaticNavigationSplitViewStyle: NavigationSplitViewStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { return configuration.stack }
}

@preconcurrency @MainActor
public struct BalancedNavigationSplitViewStyle: NavigationSplitViewStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { return configuration.stack }
}

@preconcurrency @MainActor
public struct ProminentDetailNavigationSplitViewStyle: NavigationSplitViewStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { return configuration.stack }
}

extension NavigationSplitViewStyle where Self == AutomaticNavigationSplitViewStyle {
    public static var automatic: Self { return Self() }
}

extension NavigationSplitViewStyle where Self == BalancedNavigationSplitViewStyle {
    public static var balanced: Self { return Self() }
}

extension NavigationSplitViewStyle where Self == ProminentDetailNavigationSplitViewStyle {
    public static var prominentDetail: Self { return Self() }
}

private struct SplitNavigationStyleKey: EnvironmentKey {
    static let defaultValue: (@MainActor (NavigationSplitViewStyleConfiguration) -> AnyView)? = nil
}

nonisolated public struct NavigationSplitView<Sidebar: View, Content: View, Detail: View>: View {
    private let sidebar: Sidebar
    private let content: Content?
    private let detail: Detail
    private let visibility: Binding<NavigationSplitViewVisibility>?
    private let preferred: Binding<NavigationSplitViewColumn>?
    @State private var local = NavigationSplitViewColumn.sidebar
    @Environment(\.[setting: SettingKind<SplitNavigationStyleKey>()]) private var style

    private init(
        sidebar: Sidebar, content: Content?, detail: Detail, visibility: Binding<NavigationSplitViewVisibility>?,
        preferred: Binding<NavigationSplitViewColumn>?
    ) {
        self.sidebar = sidebar
        self.content = content
        self.detail = detail
        self.visibility = visibility
        self.preferred = preferred
    }

    public init(@ViewBuilder sidebar: () -> Sidebar, @ViewBuilder content: () -> Content,
                @ViewBuilder detail: () -> Detail) {
        self.init(sidebar: sidebar(), content: content(), detail: detail(), visibility: nil, preferred: nil)
    }

    public init(columnVisibility: Binding<NavigationSplitViewVisibility>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder content: () -> Content, @ViewBuilder detail: () -> Detail) {
        self.init(
            sidebar: sidebar(), content: content(), detail: detail(), visibility: columnVisibility, preferred: nil
        )
    }

    public init(preferredCompactColumn: Binding<NavigationSplitViewColumn>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder content: () -> Content, @ViewBuilder detail: () -> Detail) {
        self.init(sidebar: sidebar(), content: content(), detail: detail(), visibility: nil,
                  preferred: preferredCompactColumn)
    }

    public init(columnVisibility: Binding<NavigationSplitViewVisibility>,
                preferredCompactColumn: Binding<NavigationSplitViewColumn>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder content: () -> Content, @ViewBuilder detail: () -> Detail) {
        self.init(sidebar: sidebar(), content: content(), detail: detail(), visibility: columnVisibility,
                  preferred: preferredCompactColumn)
    }

    public init(@ViewBuilder sidebar: () -> Sidebar, @ViewBuilder detail: () -> Detail) where Content == EmptyView {
        self.init(sidebar: sidebar(), content: nil, detail: detail(), visibility: nil, preferred: nil)
    }

    public init(columnVisibility: Binding<NavigationSplitViewVisibility>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder detail: () -> Detail) where Content == EmptyView {
        self.init(sidebar: sidebar(), content: nil, detail: detail(), visibility: columnVisibility, preferred: nil)
    }

    public init(preferredCompactColumn: Binding<NavigationSplitViewColumn>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder detail: () -> Detail) where Content == EmptyView {
        self.init(
            sidebar: sidebar(), content: nil, detail: detail(), visibility: nil, preferred: preferredCompactColumn
        )
    }

    public init(columnVisibility: Binding<NavigationSplitViewVisibility>,
                preferredCompactColumn: Binding<NavigationSplitViewColumn>, @ViewBuilder sidebar: () -> Sidebar,
                @ViewBuilder detail: () -> Detail) where Content == EmptyView {
        self.init(sidebar: sidebar(), content: nil, detail: detail(), visibility: columnVisibility,
                  preferred: preferredCompactColumn)
    }

    public var body: some View {
        let columns = CompactNavigationColumns(sidebar: AnyView(sidebar), content: content.map(AnyView.init),
                                              detail: AnyView(detail), visibility: visibility, preferred: preferred,
                                              local: $local)
        let stack = NavigationStackContent(root: columns.sidebar, split: columns)
        return onMain {
            return style?(NavigationSplitViewStyleConfiguration(stack: stack)) ?? AnyView(stack)
        }
    }
}

extension View {
    nonisolated public func navigationSplitViewStyle<Style: NavigationSplitViewStyle>(_ style: Style) -> some View {
        return environment(
            \.[setting: SettingKind<SplitNavigationStyleKey>()], { AnyView(style.makeBody(configuration: $0)) }
        )
    }

    nonisolated public func navigationSplitViewColumnWidth(_ width: CGFloat) -> some View {
        return navigationSplitViewColumnWidth(min: width, ideal: width, max: width)
    }

    nonisolated public func navigationSplitViewColumnWidth(
        min: CGFloat? = nil, ideal: CGFloat, max: CGFloat? = nil
    ) -> some View { return self }
}

@preconcurrency @MainActor
public struct _SplitViewContainer: _VariadicView.UnaryViewRoot {
    public static var _viewListOptions: Int { return 0 }
    public func body(children: _VariadicView.Children) -> some View { return children }
}

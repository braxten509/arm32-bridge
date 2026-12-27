// Collects bar settings and toolbar items for the page that owns them.
//
// Used by navigation, bottom, tab, and keyboard bars.
// Uses preferences so a view anywhere on the page can change its bar.
//
// Main parts, in order: bar settings, item settings, view modifiers, and default items.

import UIKit

struct NavigationBarSettings {
    var visibility = Visibility.automatic
    var backgroundVisibility = Visibility.automatic
    var background: ShapePaint?
    var scheme: ColorScheme?
}

struct NavigationChrome {
    var title: String?
    var titleBinding: Binding<String>?
    var subtitle: String?
    var displayMode = ToolbarTitleDisplayMode.automatic
    var titleAlignment = ToolbarTitleAlignment.automatic
    var role = ToolbarRole.automatic
    var hidesBack = false
    var hidesStatus = false
    var hidesOverlays = false
    var bars: [ToolbarPlacement: NavigationBarSettings] = [:]
    var items: [PlacedToolbarItem] = []
    var removed: Set<ToolbarDefaultItemKind> = []
    var rename: RenameAction?
    var transition: _NavigationTransitionOutputs?
    var assistiveIcon: UIImage?

    mutating func change(
        _ bars: [ToolbarPlacement], _ apply: (inout NavigationBarSettings) -> Void
    ) {
        let targets = bars.isEmpty || bars.contains(.automatic) ? [.navigationBar, .bottomBar, .tabBar] : bars
        for bar in targets { apply(&self.bars[bar, default: NavigationBarSettings()]) }
    }
}

struct PlacedToolbarItem {
    let key: AnyHashable
    let settings: NavigationToolbarItem
    let outputs: _ViewOutputs?
    let environment: EnvironmentValues
}

enum NavigationChromeKey: PreferenceKey {
    static let defaultValue: [(inout NavigationChrome) -> Void] = []

    static func reduce(value: inout Value, nextValue: () -> Value) { value += nextValue() }
}

nonisolated struct NavigationChromeModifier: ViewModifier {
    typealias Body = Never
    let change: (inout NavigationChrome, EnvironmentValues) -> Void

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let apply: (inout NavigationChrome) -> Void = { modifier.value.change(&$0, inputs.environment) }
        return body(_Graph(), inputs).telling(NavigationChromeKey.self) { $0 + [Kept(value: [apply])] }
    }
}

private struct ToolbarPageIdentity: Hashable {
    let node: Int
    let id: String
    let index: Int
}

private nonisolated struct NavigationToolbarModifier: ViewModifier {
    typealias Body = Never
    var name: String?
    let items: (EnvironmentValues) -> [NavigationToolbarItem]

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let outside = body(_Graph(), inputs)
        let records = node.reading { modifier.value.items(inputs.environment) }
        let placed = records.enumerated().compactMap { index, record -> PlacedToolbarItem? in
            guard record.shown else { return nil }
            let key = ToolbarPageIdentity(node: node.number, id: record.identity ?? modifier.value.name ?? "",
                                          index: record.identity == nil ? index : 0)
            var inner = inputs
            inner.around = inputs.around.alone
            let content: AnyView?
            switch record.kind {
            case let .view(view, _), let .titleMenu(view), let .overflow(view): content = view
            default: content = nil
            }
            let outputs = content.map { make($0, key, inner) }
            return PlacedToolbarItem(key: key, settings: record, outputs: outputs, environment: inputs.environment)
        }
        let apply: (inout NavigationChrome) -> Void = { $0.items += placed }
        return outside.telling(NavigationChromeKey.self) { $0 + [Kept(value: [apply])] }
    }
}

private nonisolated struct ChangedToolbar<Content: ToolbarContent>: ToolbarContent, CustomizableToolbarContent {
    typealias Body = Never
    let content: Content
    let change: (inout NavigationToolbarItem) -> Void

    static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let modifier = content.value
        return _ToolbarOutputs(items: toolbarItems(modifier.content, inputs).map { item in
            var item = item
            modifier.change(&item)
            return item
        })
    }
}

extension ToolbarContent {
    nonisolated public func hidden(_ hidden: Bool = true) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.shown = !hidden }
    }
    nonisolated public func contentMarginsRemoved(_ removed: Bool = true) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.margins = !removed }
    }
    nonisolated public func visibilityPriority(_ priority: ToolbarItemVisibilityPriority) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.priority = priority }
    }
    nonisolated public func sharedBackgroundVisibility(_ visibility: Visibility) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.background = visibility }
    }
    nonisolated public func axisBehavior(_ behavior: ToolbarItemAxisBehavior) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.axis = behavior }
    }
    nonisolated public func matchedTransitionSource(
        id: some Hashable, in namespace: Namespace.ID
    ) -> some ToolbarContent {
        return ChangedToolbar(content: self) { $0.transitionSource = MatchedPlaceKey(namespace: namespace, id: id) }
    }
}

extension CustomizableToolbarContent {
    nonisolated public func hidden(_ hidden: Bool = true) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.shown = !hidden }
    }
    nonisolated public func contentMarginsRemoved(_ removed: Bool = true) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.margins = !removed }
    }
    public func visibilityPriority(_ priority: ToolbarItemVisibilityPriority) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.priority = priority }
    }
    nonisolated public func sharedBackgroundVisibility(_ visibility: Visibility) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.background = visibility }
    }
    nonisolated public func axisBehavior(_ behavior: ToolbarItemAxisBehavior) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.axis = behavior }
    }
    nonisolated public func matchedTransitionSource(
        id: some Hashable, in namespace: Namespace.ID
    ) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.transitionSource = MatchedPlaceKey(namespace: namespace, id: id) }
    }
    nonisolated public func customizationBehavior(_ behavior: ToolbarCustomizationBehavior)
        -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) { $0.customization = behavior }
    }
    public func defaultCustomization() -> some CustomizableToolbarContent {
        return defaultCustomization(.automatic)
    }
    public func defaultCustomization(
        _ defaultVisibility: Visibility = .automatic, options: ToolbarCustomizationOptions = []
    ) -> some CustomizableToolbarContent {
        return ChangedToolbar(content: self) {
            if defaultVisibility != .automatic { $0.shown = defaultVisibility == .visible }
            if options.contains(.alwaysAvailable) { $0.customization = .disabled }
        }
    }
}

extension View {
    nonisolated public func toolbar<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        let item = NavigationToolbarItem(placement: .automatic, kind: .view(AnyView(content()), separate: true))
        return modifier(NavigationToolbarModifier { _ in [item] })
    }

    nonisolated public func toolbar<Content: ToolbarContent>(
        @ToolbarContentBuilder content: () -> Content
    ) -> some View {
        let content = content()
        return modifier(NavigationToolbarModifier { toolbarItems(content, .init(environment: $0)) })
    }

    nonisolated public func toolbar<Content: CustomizableToolbarContent>(
        id: String, @ToolbarContentBuilder content: () -> Content
    ) -> some View {
        let content = content()
        return modifier(NavigationToolbarModifier(name: id) { toolbarItems(content, .init(environment: $0)) })
    }

    nonisolated public func toolbar(_ visibility: Visibility, for bars: ToolbarPlacement...) -> some View {
        return navigationBarVisibility(visibility, bars)
    }

    nonisolated public func toolbarVisibility(_ visibility: Visibility, for bars: ToolbarPlacement...) -> some View {
        return navigationBarVisibility(visibility, bars)
    }

    nonisolated func navigationBarVisibility(_ visibility: Visibility, _ bars: [ToolbarPlacement]) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.change(bars) { $0.visibility = visibility } })
    }

    nonisolated public func toolbarBackground<Style: ShapeStyle>(
        _ style: Style, for bars: ToolbarPlacement...
    ) -> some View {
        return modifier(NavigationChromeModifier { chrome, environment in
            let paint = style.paint(in: environment)
            chrome.change(bars) { $0.background = paint }
        })
    }

    nonisolated public func toolbarBackground(_ visibility: Visibility, for bars: ToolbarPlacement...) -> some View {
        return navigationBarBackground(visibility, bars)
    }

    nonisolated public func toolbarBackgroundVisibility(
        _ visibility: Visibility, for bars: ToolbarPlacement...
    ) -> some View {
        return navigationBarBackground(visibility, bars)
    }

    nonisolated private func navigationBarBackground(
        _ visibility: Visibility, _ bars: [ToolbarPlacement]
    ) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in
            chrome.change(bars) { $0.backgroundVisibility = visibility }
        })
    }

    nonisolated public func toolbarColorScheme(
        _ colorScheme: ColorScheme?, for bars: ToolbarPlacement...
    ) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.change(bars) { $0.scheme = colorScheme } })
    }

    nonisolated public func toolbarRole(_ role: ToolbarRole) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.role = role })
    }

    nonisolated public func toolbarTitleAlignment(_ alignment: ToolbarTitleAlignment) -> some View {
        return environment(\.toolbarTitleAlignment, alignment).modifier(NavigationChromeModifier { chrome, _ in
            chrome.titleAlignment = alignment
        })
    }

    nonisolated public func toolbarTitleMenu<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return toolbar { ToolbarTitleMenu(content: content) }
    }

    nonisolated public func toolbarOverflowMenu<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return toolbar { ToolbarOverflowMenu(content: content) }
    }

    nonisolated public func toolbarTitleDisplayMode(_ mode: ToolbarTitleDisplayMode) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.displayMode = mode })
    }

    nonisolated public func toolbar(removing defaultItemKind: ToolbarDefaultItemKind?) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in
            if let defaultItemKind { chrome.removed.insert(defaultItemKind) }
        })
    }

    nonisolated public func contentToolbar<Content: View>(
        for placement: ContentToolbarPlacement, @ViewBuilder content: () -> Content
    ) -> some View {
        return modifier(SidebarToolbarModifier(content: AnyView(content())))
    }

    nonisolated public func contentToolbar<Content: ToolbarContent>(
        for placement: ContentToolbarPlacement, @ToolbarContentBuilder content: () -> Content
    ) -> some View {
        let content = content()
        return modifier(NavigationToolbarModifier { environment in
            guard environment.horizontalSizeClass != .compact else { return [] }
            return toolbarItems(content, .init(environment: environment))
        })
    }
}

private nonisolated struct SidebarToolbarModifier: ViewModifier {
    typealias Body = Never
    let content: AnyView
    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let outside = body(_Graph(), inputs)
        guard inputs.environment.horizontalSizeClass != .compact else { return outside }
        let toolbar = make(modifier.value.content, "sidebar toolbar", inputs)
        return .joined([outside, toolbar])
    }
}

private struct ToolbarTitleAlignmentKey: EnvironmentKey {
    static let defaultValue = ToolbarTitleAlignment.automatic
}

extension EnvironmentValues {
    public var toolbarTitleAlignment: ToolbarTitleAlignment {
        get { return self[ToolbarTitleAlignmentKey.self] }
        set { self[ToolbarTitleAlignmentKey.self] = newValue }
    }

    public var toolbarVerticalEdge: HorizontalEdge? { return nil }
}

extension View {
    nonisolated public func toolbarContainerBehavior(_ behavior: ToolbarContainerBehavior) -> some View { return self }
    nonisolated public func toolbarVerticalBehavior(_ behavior: ToolbarVerticalBehavior) -> some View { return self }
    nonisolated public func toolbarVerticalCompressionBehavior(
        _ behavior: ToolbarVerticalCompressionBehavior
    ) -> some View { return self }
    nonisolated public func toolbarMinimizationBehavior(
        _ behavior: ToolbarMinimizationBehavior, for bars: ToolbarPlacement...
    ) -> some View { return self }
    nonisolated public func toolbarMinimizationRestoration(
        _ restoration: ToolbarMinimizationRestoration, for bars: ToolbarPlacement...
    ) -> some View { return self }
    nonisolated public func toolbarMinimizationSafeAreaAdjustment(
        _ adjustment: ToolbarMinimizationSafeAreaAdjustment, for bars: ToolbarPlacement...
    ) -> some View { return self }
    nonisolated public func windowToolbarFullScreenVisibility(
        _ visibility: WindowToolbarFullScreenVisibility
    ) -> some View { return self }
}

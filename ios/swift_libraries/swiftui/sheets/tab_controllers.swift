// Shows active tabs and pages using UIKit container controllers.
//
// Used by the built-in tab view styles.
// Uses tab metadata and the parent's view entries.
//
// Main parts, in order: TabView, tab selection, and the UIKit container.

import CoreGraphics
import UIKit

nonisolated public struct TabView<SelectionValue: Hashable, Content: View>: View {
    private let selection: Binding<SelectionValue>?
    private let content: Content

    nonisolated public init(selection: Binding<SelectionValue>?, @ViewBuilder content: () -> Content) {
        self.selection = selection
        self.content = content()
    }

    nonisolated public init<Built: TabContent>(
        selection: Binding<SelectionValue>, @TabContentBuilder<SelectionValue> content: () -> Built
    ) where Content == TabContentBuilder<SelectionValue>.Content<Built> {
        self.selection = selection
        self.content = Content(content: content())
    }

    nonisolated public var body: some View {
        return TabContainer(selection: selection, content: content)
    }
}

extension TabView where SelectionValue == Int {
    nonisolated public init(@ViewBuilder content: () -> Content) {
        self.init(selection: nil, content: content)
    }
}

extension TabView {
    nonisolated public init<Built: TabContent>(
        @TabContentBuilder<Never> content: () -> Built
    ) where SelectionValue == Never, Content == TabContentBuilder<Never>.Content<Built> {
        self.selection = nil
        self.content = Content(content: content())
    }
}

private nonisolated struct TabContainer<Selection: Hashable, Content: View>: View {
    let selection: Binding<Selection>?
    let content: Content
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let installed = inputs.environment[TabStyleKey.self]
        return installed.make(value.selection, AnyView(value.content), inputs)
    }
}

private nonisolated struct TabItemContent: View {
    let item: Item
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return _ViewOutputs(items: { [view.value.item] })
    }
}

private struct TabEntry<Selection: Hashable> {
    let key: AnyHashable
    let selection: Selection?
    let item: Item
    let metadata: TabMetadata
}

func makeTabContainer<Style: TabViewStyle, Selection: Hashable>(
    _ value: _TabViewValue<Style, Selection>, _ inputs: _ViewInputs, style: TabDisplayStyle
) -> _ViewOutputs {
    var inside = inputs
    inside.around.isListed = true
    inside.around.isLazy = false
    let node = inputs.node
    let placement: TabBarPlacement
    switch style {
    case .pages: placement = .pageIndicator
    case .sidebar, .bar: placement = .bottomBar
    }
    inside.environment[TabPlacementKey.self] = placement
    let environment = inside.environment
    let customization = node.reading { environment[TabCustomizationKey.self]?.wrappedValue }
    let selection = node.reading { value.selection?.wrappedValue }
    let outputs = make(value.content, "tab contents", inside)
    let controller = onMain {
        if let kept = node.kept["tab container"] as? TabsDelivery<Selection>, kept.style == style { return kept }
        if let old = node.kept["tab container"] as? TabsDelivery<Selection> { old.remove() }
        let made = TabsDelivery<Selection>(style: style)
        node.kept["tab container"] = made
        if let parent = node.updates.host?.controller {
            parent.addChild(made.controller)
            node.updates.afterwards { onMain { made.controller.didMove(toParent: parent) } }
        }
        node.atEnd { onMain { made.remove() } }
        return made
    }
    let refresh = {
        let entries: [TabEntry<Selection>] = outputs.entries().known().enumerated().compactMap { index, pair in
            let item = pair.item
            let metadata = item.trait(TabMetadataKey.self)
            guard !metadata.isHidden, metadata.placement != .sidebarOnly, !item.isLeaving else { return nil }
            if let id = metadata.id {
                let visibility = customization?[tab: id].tabBarVisibility ?? .automatic
                if visibility == .hidden { return nil }
                if visibility == .automatic && metadata.visibility[.tabBar] == .hidden { return nil }
            } else if metadata.visibility[.tabBar] == .hidden { return nil }
            let selected = ContainerValues(of: item).tag(for: Selection.self)
                ?? item.identities.last?.base as? Selection
                ?? index as? Selection
            let key: AnyHashable
            if let id = metadata.id { key = AnyHashable(id) }
            else if let selected { key = AnyHashable(selected) }
            else if let id = item.identities.last { key = id }
            else { key = AnyHashable(pair.key) }
            return TabEntry(key: key, selection: selected, item: item, metadata: metadata)
        }
        onMain {
            controller.change(entries, selected: selection, environment: environment) { selection in
                node.updates.afterwards { value.selection?.wrappedValue = selection }
            }
        }
    }
    node.updates.watch(node, refresh)
    let shown = onMain { controller.controller.view! }
    let item = Item.showing(shown, inputs) { proposed in
        return proposed.replacingUnspecifiedDimensions(by: CGSize(width: 10, height: 10))
    }
    return _ViewOutputs(items: { [item] })
}

@MainActor
private final class TabsDelivery<Selection: Hashable>: NSObject, UITabBarControllerDelegate {
    let style: TabDisplayStyle
    let controller: UIViewController
    private var byKey: [AnyHashable: UIHostingController<AnyView>] = [:]
    private var order: [AnyHashable] = []
    private var selected: AnyHashable?
    private var sendSelection: ((Selection) -> Void)?
    private var selections: [AnyHashable: Selection] = [:]
    private var accessory: UIHostingController<AnyView>?

    init(style: TabDisplayStyle) {
        self.style = style
        switch style {
        case .bar, .sidebar:
            controller = UITabBarController()
        case .pages(let mode, let vertical):
            controller = TabPagesController(mode: mode, vertical: vertical)
        }
        super.init()
        if let tabs = controller as? UITabBarController { tabs.delegate = self }
        if let pages = controller as? TabPagesController {
            pages.select = { [weak self] controller in self?.which(controller) }
        }
    }

    func change(
        _ entries: [TabEntry<Selection>], selected wanted: Selection?, environment: EnvironmentValues,
        send: @escaping (Selection) -> Void
    ) {
        sendSelection = send
        var kept: [AnyHashable: UIHostingController<AnyView>] = [:]
        var listed: [UIViewController] = []
        var keys: [AnyHashable] = []
        var values: [AnyHashable: Selection] = [:]
        var target: AnyHashable?
        for entry in entries {
            let key = entry.key
            guard kept[key] == nil else { continue }
            let root = entry.metadata.content ?? AnyView(TabItemContent(item: entry.item))
            let host = byKey[key] ?? UIHostingController(rootView: root)
            host.change(root, environment)
            dress(host, entry.metadata, environment)
            kept[key] = host
            if let selection = entry.selection {
                values[key] = selection
                if let wanted, selection == wanted { target = key }
            }
            keys.append(key)
            listed.append(host)
        }
        if target == nil, let selected, kept[selected] != nil { target = selected }
        if target == nil { target = keys.first }
        let changed = keys != order
        order = keys
        byKey = kept
        selections = values
        selected = target

        if let tabs = controller as? UITabBarController {
            if changed { tabs.setViewControllers(listed, animated: false) }
            if let target, let wanted = kept[target], tabs.selectedViewController !== wanted {
                tabs.selectedViewController = wanted
            }
            showAccessory(on: tabs, environment: environment)
        } else if let pages = controller as? TabPagesController {
            pages.change(listed, selected: target.flatMap { kept[$0] }, environment: environment)
        }
    }

    private func dress(
        _ host: UIHostingController<AnyView>, _ metadata: TabMetadata, _ environment: EnvironmentValues
    ) {
        let title = metadata.title?._resolveText(in: environment)
        let image = metadata.image?.resolved(environment)
        if host.tabBarItem.title != title { host.tabBarItem.title = title }
        if host.tabBarItem.image !== image { host.tabBarItem.image = image }
        host.tabBarItem.badgeValue = metadata.badge?._resolveText(in: environment)
        host.tabBarItem.isEnabled = !metadata.isDisabled
        host.tabBarItem.accessibilityLabel = metadata.accessibilityLabel?._resolveText(in: environment) ?? title
        host.tabBarItem.accessibilityHint = metadata.accessibilityHint?._resolveText(in: environment)
        host.tabBarItem.accessibilityValue = metadata.accessibilityValue?._resolveText(in: environment)
        host.tabBarItem.accessibilityIdentifier = metadata.accessibilityIdentifier
        host.tabBarItem.accessibilityUserInputLabels = metadata.accessibilityInputLabels?.map {
            $0._resolveText(in: environment)
        }
    }

    private func showAccessory(on tabs: UITabBarController, environment: EnvironmentValues) {
        guard let content = environment[TabAccessoryKey.self] else {
            if let accessory {
                accessory.willMove(toParent: nil)
                accessory.view.removeFromSuperview()
                accessory.removeFromParent()
                self.accessory = nil
            }
            return
        }
        let host = accessory ?? UIHostingController(rootView: content)
        var settings = environment
        settings[TabAccessoryPlacementKey.self] = .expanded
        host.change(content, settings)
        if accessory == nil {
            tabs.addChild(host)
            tabs.view.addSubview(host.view)
            host.didMove(toParent: tabs)
            accessory = host
        }
        let bar = tabs.tabBar.frame
        let width = tabs.view.bounds.size.width
        let height = host.measurePresentation(ProposedViewSize(width: width, height: nil)).height
        host.view.frame = CGRect(0, bar.top - height, width, height)
    }

    func tabBarController(_ tabBarController: UITabBarController, didSelect viewController: UIViewController) {
        which(viewController)
    }

    private func which(_ controller: UIViewController) {
        guard let key = order.first(where: { byKey[$0] === controller }) else { return }
        selected = key
        if let selection = selections[key] { sendSelection?(selection) }
    }

    func remove() {
        controller.willMove(toParent: nil)
        controller.viewIfLoaded?.removeFromSuperview()
        controller.removeFromParent()
    }
}

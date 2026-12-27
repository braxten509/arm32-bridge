// Opens a contextual menu for a view or for selected rows.
//
// Used by view and table row modifiers and by lists with a selection.
// Uses UIKit interactions and SwiftUI menu action collection.
//
// Main parts, in order: modifiers, selection, and interaction delivery.

import Foundation
import UIKit

public struct ContextMenu<MenuItems: View> {
    let items: MenuItems

    public init(@ViewBuilder menuItems: () -> MenuItems) { items = menuItems() }
}

extension View {
    nonisolated public func contextMenu<MenuItems: View>(_ contextMenu: ContextMenu<MenuItems>?) -> some View {
        return modifier(AttachedContextMenu(items: contextMenu?.items, preview: Optional<EmptyView>.none))
    }

    nonisolated public func contextMenu<MenuItems: View>(@ViewBuilder menuItems: () -> MenuItems) -> some View {
        return modifier(AttachedContextMenu(items: menuItems(), preview: Optional<EmptyView>.none))
    }

    nonisolated public func contextMenu<MenuItems: View, Preview: View>(
        @ViewBuilder menuItems: () -> MenuItems, @ViewBuilder preview: () -> Preview
    ) -> some View {
        let preview = preview()
        return modifier(
            AttachedContextMenu(items: menuItems(), preview: Preview.self == EmptyView.self ? nil : preview)
        )
    }

    nonisolated public func contextMenu<Identity: Hashable, MenuItems: View>(
        forSelectionType itemType: Identity.Type = Identity.self,
        @ViewBuilder menu: @escaping (Set<Identity>) -> MenuItems, primaryAction: ((Set<Identity>) -> Void)? = nil
    ) -> some View {
        let settings = SelectionMenu(
            type: ObjectIdentifier(itemType), menu: { identities in
                AnyView(menu(Set(identities.compactMap { $0.base as? Identity })))
            }, primaryAction: primaryAction.map { action in
                { identities in action(Set(identities.compactMap { $0.base as? Identity })) }
            })
        return environment(\.[setting: SettingKind<SelectionMenuKey>()], settings)
    }
}

private nonisolated struct AttachedContextMenu<MenuItems: View, Preview: View>: ViewModifier {
    let items: MenuItems?
    let preview: Preview?
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let made = body(_Graph(), inputs)
            guard let items = modifier.value.items else { return made }
            let menu = makeMenuContent(items, "context actions", inputs)
            let preview = modifier.value.preview.map { view in
                return { @MainActor in
                    let controller = UIHostingController(rootView: view)
                    controller.environment = inputs.environment
                    controller.preferredContentSize = controller.sizeThatFits(in: CGSize(width: 320, height: 480))
                    return controller as UIViewController
                }
            }
            return made.changingEach { key, item in
                withContextMenu(item, inputs, "context \(key)", preview: preview) { nativeMenuElements(menu) }
            }
        }
    }
}

struct SelectionMenu {
    let type: ObjectIdentifier
    let menu: (Set<AnyHashable>) -> AnyView
    let primaryAction: ((Set<AnyHashable>) -> Void)?
}

struct SelectionMenuKey: EnvironmentKey { static let defaultValue: SelectionMenu? = nil }

func listSelectionMenu<Value: Hashable>(
    _ item: Item, _ key: PartKey, _ inputs: _ViewInputs, identity: Value?, selection: ListSelection<Value>
) -> Item {
    guard let settings = inputs.environment[SelectionMenuKey.self],
        settings.type == ObjectIdentifier(Value.self), let identity else { return item }
    let target = {
        return selection.contains(identity) ? selection.menuIdentities : Set([AnyHashable(identity)])
    }
    let primary = settings.primaryAction.map { action in { action(target()) } }
    return withContextMenu(item, inputs, "selection menu \(key)", primaryAction: primary) {
        let content = settings.menu(target())
        let scope = Node(updates: inputs.node.updates, parent: nil, kind: AnyView.self)
        let made = makeMenuContent(content, "selection actions", inputs.at(scope))
        let elements = nativeMenuElements(made)
        scope.end()
        return elements
    }
}

private func withContextMenu(
    _ item: Item, _ inputs: _ViewInputs, _ key: String, preview: (@MainActor () -> UIViewController)? = nil,
    primaryAction: (() -> Void)? = nil, elements: @escaping @MainActor () -> [UIMenuElement]
) -> Item {
    return grouped(item, inputs, key) { view in
        onMain {
            let name = "interaction \(key)"
            let delivery = inputs.node.kept[name] as? ContextMenuDelivery ?? ContextMenuDelivery(view)
            inputs.node.kept[name] = delivery
            delivery.order = inputs.environment.menuOrder.nativeOrder
            delivery.elements = elements
            delivery.preview = preview
            delivery.primaryAction = primaryAction
            delivery.primaryTap.isEnabled = primaryAction != nil
        }
    }
}

@MainActor
private final class ContextMenuDelivery: NSObject, UIContextMenuInteractionDelegate {
    var elements: () -> [UIMenuElement] = { [] }
    var preview: (() -> UIViewController)?
    var primaryAction: (() -> Void)?
    var order = UIContextMenuConfiguration.ElementOrder.automatic
    let primaryTap = UITapGestureRecognizer()

    init(_ view: UIView) {
        super.init()
        view.addInteraction(UIContextMenuInteraction(delegate: self))
        primaryTap.addTarget(self, action: #selector(activate))
        primaryTap.numberOfTapsRequired = 2
        primaryTap.cancelsTouchesInView = false
        view.addGestureRecognizer(primaryTap)
    }

    @objc private func activate() { primaryAction?() }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint
    ) -> UIContextMenuConfiguration? {
        let children = elements()
        guard !children.isEmpty else { return nil }
        let configuration = UIContextMenuConfiguration(__identifier: nil, previewProvider: preview) { _ in
            UIMenu(title: "", children: children)
        }
        configuration.preferredMenuElementOrder = order
        return configuration
    }
}

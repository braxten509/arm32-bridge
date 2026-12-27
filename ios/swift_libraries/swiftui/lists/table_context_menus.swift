// Presents UIKit context menus from table row content.
//
// Used by table rows with actions or previews.
// Uses button styles to collect actions and a native interaction to show them.
//
// Main parts, in order: actions, menu delegate, and the row modifier.

import UIKit

private struct RowMenuActions: PreferenceKey {
    static let defaultValue: [UIAction] = []
    static func reduce(value: inout [UIAction], nextValue: () -> [UIAction]) { value += nextValue() }
}

private struct RowMenuButtonStyle: PrimitiveButtonStyle {
    @Environment(\.self) var environment

    func makeBody(configuration: Configuration) -> some View {
        let text = presentationLabelPart(Text.self, in: configuration.label)?._resolveText(in: environment)
        let image = presentationLabelPart(Image.self, in: configuration.label)?.resolved(environment)
        var attributes: UIMenuElement.Attributes = []
        if configuration.role == .destructive { attributes.insert(.destructive) }
        if !environment.isEnabled { attributes.insert(.disabled) }
        let action = UIAction(title: text ?? "", image: image, attributes: attributes) { _ in
            onMain { configuration.trigger() }
        }
        return EmptyView().preference(key: RowMenuActions.self, value: [action])
    }
}

private final class RowMenuDelegate: NSObject, UIContextMenuInteractionDelegate {
    var actions: () -> [UIAction] = { [] }
    var preview: AnyView?
    var installed = false

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint
    ) -> UIContextMenuConfiguration? {
        let actions = actions()
        guard !actions.isEmpty else { return nil }
        let previewProvider: UIContextMenuContentPreviewProvider? = preview.map { preview in
            return { UIHostingController(rootView: preview) }
        }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: previewProvider) { _ in
            UIMenu(children: actions)
        }
    }
}

nonisolated struct TableContextMenu: ViewModifier {
    let menu: AnyView
    let preview: AnyView?
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let content = body(_Graph(), inputs)
        let menu = modifier.value.menu.buttonStyle(RowMenuButtonStyle())
        var menuInputs = inputs
        menuInputs.around = menuInputs.around.alone
        let made = make(menu, "menu actions", menuInputs)
        let delegate = inputs.node.kept["menu delegate"] as? RowMenuDelegate ?? RowMenuDelegate()
        inputs.node.kept["menu delegate"] = delegate
        delegate.actions = { made.preference(RowMenuActions.self) }
        delegate.preview = modifier.value.preview
        return content.gathering { items in
            guard !items.isEmpty else { return [] }
            return [grouped(items.count == 1 ? items[0] : layered(items, .center), inputs, "table menu") { host in
                guard !delegate.installed else { return }
                host.addInteraction(UIContextMenuInteraction(delegate: delegate))
                delegate.installed = true
            }]
        }
    }
}

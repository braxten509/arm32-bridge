// Turns SwiftUI menu content into actions and attaches menus to UIKit controls.
//
// Used by menus, context menus and menu pickers.
// Uses button styles to read actions through the view tree.
//
// Main parts, in order: action collection, section grouping, and the menu label.

import CoreGraphics
import Foundation
import UIKit

struct CollectingMenuKey: EnvironmentKey { static let defaultValue = false }

private struct MenuElementKey: _ViewTraitKey {
    static var defaultValue: UIMenuElement? { return nil }
}

func menuEntry(_ element: UIMenuElement) -> _ViewOutputs {
    return _ViewOutputs {
        var item = Item(size: { _ in .zero }, place: { _, _, _ in })
        item.traits[ObjectIdentifier(MenuElementKey.self)] = Kept(value: Optional(element))
        return [item]
    }
}

private struct MenuActionStyle: PrimitiveButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.[setting: SettingKind<MenuDismissKey>()]) private var dismissBehavior

    func makeBody(configuration: Configuration) -> some View {
        let text = presentationLabelPart(Text.self, in: configuration.label)
        let image = presentationLabelPart(Image.self, in: configuration.label)
        return MenuActionPart(
            text: text, image: image, role: configuration.role, isEnabled: isEnabled,
            dismissBehavior: dismissBehavior, run: { configuration.trigger() })
    }
}

private struct MenuToggleStyle: ToggleStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.[setting: SettingKind<MenuDismissKey>()]) private var dismissBehavior

    func makeBody(configuration: Configuration) -> some View {
        let state: UIMenuElement.State = configuration.isMixed ? .mixed : (configuration.isOn ? .on : .off)
        return MenuActionPart(
            text: presentationLabelPart(Text.self, in: configuration.label),
            image: presentationLabelPart(Image.self, in: configuration.label),
            role: nil, isEnabled: isEnabled, dismissBehavior: dismissBehavior, state: state,
            run: { configuration.$isOn.wrappedValue.toggle() })
    }
}

private struct MenuActionPart: View {
    let text: Text?
    let image: Image?
    let role: ButtonRole?
    let isEnabled: Bool
    let dismissBehavior: MenuActionDismissBehavior
    var state: UIMenuElement.State = .off
    let run: @MainActor () -> Void
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let part = view.value
            var attributes: UIMenuElement.Attributes = []
            if !part.isEnabled { attributes.insert(.disabled) }
            if part.role == .destructive { attributes.insert(.destructive) }
            if part.dismissBehavior == .disabled { attributes.insert(.keepsMenuPresented) }
            let action = UIAction(
                title: part.text?._resolveText(in: inputs.environment) ?? "",
                image: part.image?.resolved(inputs.environment),
                attributes: attributes, state: part.state
            ) { _ in part.run() }
            return menuEntry(action)
        }
    }
}

@MainActor
func makeMenuContent<Content: View>(_ content: Content, _ key: AnyHashable, _ inputs: _ViewInputs) -> _ViewOutputs {
    var inside = inputs
    inside.around = inside.around.alone
    inside.environment[CollectingMenuKey.self] = true
    return make(content.buttonStyle(MenuActionStyle()).toggleStyle(MenuToggleStyle()), key, inside)
}

@MainActor
func nativeMenuElements(_ output: _ViewOutputs) -> [UIMenuElement] {
    var elements: [UIMenuElement] = []
    var section: SectionMark?
    var grouped: [UIMenuElement] = []
    func finishSection() {
        if !grouped.isEmpty {
            elements.append(UIMenu(title: "", options: .displayInline, children: grouped))
            grouped = []
        }
    }
    for item in output.items() {
        if item.section?.mark !== section {
            finishSection()
            section = item.section?.mark
        }
        guard let element = item.trait(MenuElementKey.self) else { continue }
        if section == nil { elements.append(element) } else { grouped.append(element) }
    }
    finishSection()
    return elements
}

nonisolated struct NativeMenuLabel<Label: View>: View {
    let elements: @MainActor () -> [UIMenuElement]
    let primaryAction: (() -> Void)?
    let label: Label
    let title: Text?
    typealias Body = Never

    init(
        elements: @escaping @MainActor () -> [UIMenuElement], primaryAction: (() -> Void)?,
        title: Text? = nil, @ViewBuilder label: () -> Label
    ) {
        (self.elements, self.primaryAction, self.title, self.label) = (elements, primaryAction, title, label())
    }

    init(actions: [UIMenuElement], primaryAction: (() -> Void)?, @ViewBuilder label: () -> Label) {
        self.init(elements: { actions }, primaryAction: primaryAction, label: label)
    }

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let value = view.value
            let made = make(value.label, "native menu label", inputs)
            let node = inputs.node
            let button = node.kept["native menu button"] as? NativeMenuButton ?? NativeMenuButton(frame: .zero)
            node.kept["native menu button"] = button
            button.primaryAction = value.primaryAction
            button.showsMenuAsPrimaryAction = value.primaryAction == nil
            button.preferredMenuElementOrder = inputs.environment.menuOrder.nativeOrder
            button.isEnabled = inputs.environment.isEnabled
            button.isAccessibilityElement = true
            button.accessibilityLabel = value.title?._resolveText(in: inputs.environment)
            return made.gathering { items in
                let label = layered(items, .center)
                return [label.placed { place, look, host, placeLabel in
                    placeLabel(place, look, host)
                    button.menu = onMain { UIMenu(title: "", children: value.elements()) }
                    host.show(button, place.rectangle, look, inputs)
                }]
            }
        }
    }
}

@MainActor
private final class NativeMenuButton: UIButton {
    var primaryAction: (() -> Void)?

    override init(frame: CGRect) {
        super.init(frame: frame)
        addTarget(self, action: #selector(activate), for: .primaryActionTriggered)
    }

    required init?(coder: NSCoder) { return nil }

    @objc private func activate() { primaryAction?() }
}

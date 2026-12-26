// Shows SwiftUI alerts and confirmation actions in UIKit.
//
// Used by alert, action sheet, and confirmation dialog modifiers.
// Uses native alert controllers and the button style supplied to dialog actions.
//
// Main parts, in order: alert values, action collection, and alert presentation.

import Foundation
import UIKit

public struct Alert {
    let title: Text
    let message: Text?
    let buttons: [Button]

    public struct Button {
        let label: Text
        let style: UIAlertAction.Style
        let action: (() -> Void)?

        public static func `default`(_ label: Text, action: (() -> Void)? = {}) -> Self {
            return Self(label: label, style: .default, action: action)
        }

        public static func cancel(_ label: Text, action: (() -> Void)? = {}) -> Self {
            return Self(label: label, style: .cancel, action: action)
        }

        public static func cancel(_ action: (() -> Void)? = {}) -> Self {
            return cancel(Text("Cancel"), action: action)
        }

        public static func destructive(_ label: Text, action: (() -> Void)? = {}) -> Self {
            return Self(label: label, style: .destructive, action: action)
        }
    }

    public init(title: Text, message: Text? = nil, dismissButton: Button? = nil) {
        self.title = title
        self.message = message
        buttons = [dismissButton ?? .default(Text("OK"))]
    }

    public init(title: Text, message: Text? = nil, primaryButton: Button, secondaryButton: Button) {
        self.title = title
        self.message = message
        buttons = [primaryButton, secondaryButton]
    }

    public static func sideBySideButtons(
        title: Text, message: Text? = nil, primaryButton: Button, secondaryButton: Button
    ) -> Self {
        return Self(title: title, message: message, primaryButton: primaryButton, secondaryButton: secondaryButton)
    }
}

public struct ActionSheet {
    public typealias Button = Alert.Button
    let title: Text
    let message: Text?
    let buttons: [Button]

    public init(title: Text, message: Text? = nil, buttons: [Button] = [.cancel()]) {
        self.title = title
        self.message = message
        self.buttons = buttons
    }
}

public struct DialogSeverity: Equatable, Sendable {
    private let value: Int
    public static let automatic = Self(value: 0)
    public static let critical = Self(value: 1)
    public static let standard = Self(value: 2)
}

public struct MenuActionDismissBehavior: Equatable {
    private let value: Int
    public static let automatic = Self(value: 0)
    public static let enabled = Self(value: 1)
    public static let disabled = Self(value: 2)
}

struct DialogIconKey: EnvironmentKey { static let defaultValue: Image? = nil }
struct DialogSeverityKey: EnvironmentKey { static let defaultValue = DialogSeverity.automatic }
struct DialogSuppressionKey: EnvironmentKey { static let defaultValue: (Text, Binding<Bool>)? = nil }
struct MenuDismissKey: EnvironmentKey { static let defaultValue = MenuActionDismissBehavior.automatic }

/// Finds the title and picture under the types SwiftUI uses to wrap a label.
func presentationLabelPart<Part>(_ type: Part.Type, in value: Any, depth: Int = 12) -> Part? {
    if let part = value as? Part { return part }
    guard depth > 0 else { return nil }
    let mirror = Mirror(reflecting: value)
    guard let style = mirror.displayStyle, style != .class || value is AnyViewStorageBase else { return nil }
    for child in mirror.children {
        if let found = presentationLabelPart(type, in: child.value, depth: depth - 1) { return found }
    }
    return nil
}

private struct DialogButtonsKey: PreferenceKey {
    static let defaultValue: [Alert.Button] = []
    static func reduce(value: inout Value, nextValue: () -> Value) { value += nextValue() }
}

private struct PresentedDialogButtonStyle: PrimitiveButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        let label = presentationLabelPart(Text.self, in: configuration.label) ?? Text("")
        let style: UIAlertAction.Style
        switch configuration.role {
        case .cancel: style = .cancel
        case .destructive: style = .destructive
        default: style = .default
        }
        return EmptyView().preference(
            key: DialogButtonsKey.self,
            value: [Alert.Button(label: label, style: style, action: { onMain { configuration.trigger() } })])
    }
}

nonisolated struct DialogDescription {
    let identity: AnyHashable
    let title: Text?
    let message: Text?
    let actions: AnyView?
    let buttons: [Alert.Button]
    let isSheet: Bool
    let clear: () -> Void
}

nonisolated struct PresentationDialog: ViewModifier {
    let description: DialogDescription?
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let environment = inputs.environment
        var actions = modifier.value.description?.buttons ?? []
        if let built = modifier.value.description?.actions {
            let styled = onMain { built.buttonStyle(PresentedDialogButtonStyle()) }
            let outputs = make(styled, "dialog actions", inputs)
            actions = outputs.preference(DialogButtonsKey.self)
        }
        let delivery = DeliveredPresentation {
            guard let description = modifier.value.description else { return nil }
            return PresentationRequest(identity: description.identity, clear: description.clear, build: { delivery, owner in
                let title = description.title?._resolveText(in: environment)
                let message = description.message?._resolveText(in: environment)
                let alert = UIAlertController(
                    title: title, message: message, preferredStyle: description.isSheet ? .actionSheet : .alert)
                var buttons = actions
                if description.isSheet, !buttons.contains(where: { $0.style == .cancel }) { buttons.append(.cancel()) }
                if buttons.isEmpty { buttons = [.default(Text("OK"))] }
                var cancelAdded = false
                for button in buttons {
                    if button.style == .cancel {
                        guard !cancelAdded else { continue }
                        cancelAdded = true
                    }
                    alert.addAction(UIAlertAction(
                        title: button.label._resolveText(in: environment), style: button.style
                    ) { [weak delivery] _ in
                        delivery?.selected { button.action?() }
                    })
                }
                if let popover = alert.popoverPresentationController {
                    let spot = delivery.attachment
                    popover.sourceView = owner.view
                    popover.sourceRect = owner.view.convert(spot.onScreen(spot.visible), from: nil)
                }
                return alert
            })
        }
        return DeliveredPresentation._makeView(modifier: _GraphValue(delivery), inputs: inputs, body: body)
    }
}

extension View {
    nonisolated func presentDialog<A: View, M: View>(
        title: Text?, identity: AnyHashable?, isSheet: Bool,
        actions: A?, message: M?, clear: @escaping () -> Void
    ) -> some View {
        let description = identity.map {
            DialogDescription(
                identity: $0, title: title, message: message.flatMap { presentationLabelPart(Text.self, in: $0) },
                actions: actions.map(AnyView.init), buttons: [], isSheet: isSheet, clear: clear)
        }
        return modifier(PresentationDialog(description: description))
    }

    nonisolated public func alert(isPresented: Binding<Bool>, content: () -> Alert) -> some View {
        let description: DialogDescription?
        if isPresented.wrappedValue {
            let alert = content()
            description = DialogDescription(
                identity: true, title: alert.title, message: alert.message, actions: nil,
                buttons: alert.buttons, isSheet: false, clear: { isPresented.wrappedValue = false })
        } else { description = nil }
        return modifier(PresentationDialog(description: description))
    }

    nonisolated public func alert<Item: Identifiable>(
        item: Binding<Item?>, content: (Item) -> Alert
    ) -> some View {
        let description = item.wrappedValue.map { itemValue in
            let alert = content(itemValue)
            return DialogDescription(
                identity: AnyHashable(itemValue.id), title: alert.title, message: alert.message,
                actions: nil, buttons: alert.buttons, isSheet: false, clear: { item.wrappedValue = nil })
        }
        return modifier(PresentationDialog(description: description))
    }

    nonisolated public func actionSheet(isPresented: Binding<Bool>, content: () -> ActionSheet) -> some View {
        let description: DialogDescription?
        if isPresented.wrappedValue {
            let sheet = content()
            description = DialogDescription(
                identity: true, title: sheet.title, message: sheet.message, actions: nil,
                buttons: sheet.buttons, isSheet: true, clear: { isPresented.wrappedValue = false })
        } else { description = nil }
        return modifier(PresentationDialog(description: description))
    }

    nonisolated public func actionSheet<T: Identifiable>(
        item: Binding<T?>, content: (T) -> ActionSheet
    ) -> some View {
        let description = item.wrappedValue.map { itemValue in
            let sheet = content(itemValue)
            return DialogDescription(
                identity: AnyHashable(itemValue.id), title: sheet.title, message: sheet.message,
                actions: nil, buttons: sheet.buttons, isSheet: true, clear: { item.wrappedValue = nil })
        }
        return modifier(PresentationDialog(description: description))
    }

    nonisolated public func dialogIcon(_ icon: Image?) -> some View {
        return environment(\.[setting: SettingKind<DialogIconKey>()], icon)
    }

    nonisolated public func dialogSeverity(_ severity: DialogSeverity) -> some View {
        return environment(\.[setting: SettingKind<DialogSeverityKey>()], severity)
    }

    nonisolated public func dialogSuppressionToggle(_ label: Text, isSuppressed: Binding<Bool>) -> some View {
        return environment(\.[setting: SettingKind<DialogSuppressionKey>()], (label, isSuppressed))
    }

    nonisolated public func dialogSuppressionToggle(
        _ titleKey: LocalizedStringKey, isSuppressed: Binding<Bool>
    ) -> some View {
        return dialogSuppressionToggle(Text(titleKey), isSuppressed: isSuppressed)
    }

    nonisolated public func dialogSuppressionToggle<S: StringProtocol>(
        _ title: S, isSuppressed: Binding<Bool>
    ) -> some View {
        return dialogSuppressionToggle(Text(verbatim: String(title)), isSuppressed: isSuppressed)
    }

    nonisolated public func dialogSuppressionToggle(isSuppressed: Binding<Bool>) -> some View {
        return dialogSuppressionToggle(Text("Do not show this again"), isSuppressed: isSuppressed)
    }

    nonisolated public func menuActionDismissBehavior(_ behavior: MenuActionDismissBehavior) -> some View {
        return environment(\.[setting: SettingKind<MenuDismissKey>()], behavior)
    }
}

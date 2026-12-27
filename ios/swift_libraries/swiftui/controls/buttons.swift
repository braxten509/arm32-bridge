// Shows button labels and runs actions through the installed button style.
//
// Used by buttons, links, and controls with press actions.
// Uses the environment for styles and the touch engine for presses.
//
// Main parts, in order: button values, style labels, style selection, and presses.

import CoreGraphics
import DeveloperToolsSupport
import Foundation
import UIKit

public struct ButtonRole: Equatable, Sendable {
    private let kind: Int
    public static let destructive = Self(kind: 0)
    public static let cancel = Self(kind: 1)
    public static let confirm = Self(kind: 2)
    public static let close = Self(kind: 3)
}

public struct ButtonRepeatBehavior: Hashable, Sendable {
    private let kind: Int
    public static let automatic = Self(kind: 0)
    public static let enabled = Self(kind: 1)
    public static let disabled = Self(kind: 2)
}

public struct ButtonSizing: Hashable, Sendable {
    private let kind: Int
    public static var automatic: Self { return Self(kind: 0) }
    public static var flexible: Self { return Self(kind: 1) }
    public static var fitted: Self { return Self(kind: 2) }
}

nonisolated public struct Button<Label: View>: View {
    let label: Label
    let role: ButtonRole?
    let action: @MainActor () -> Void

    @preconcurrency nonisolated public init(action: @escaping @MainActor () -> Void, @ViewBuilder label: () -> Label) {
        self.init(role: nil, action: action, label: label)
    }

    @preconcurrency nonisolated public init(
        role: ButtonRole?, action: @escaping @MainActor () -> Void, @ViewBuilder label: () -> Label
    ) {
        (self.label, self.role, self.action) = (label(), role, action)
    }

    nonisolated public var body: some View { return ButtonSurface(label: label, role: role, action: action) }
}

extension Button where Label == PrimitiveButtonStyleConfiguration.Label {
    nonisolated public init(_ configuration: PrimitiveButtonStyleConfiguration) {
        self.init(role: configuration.role, action: configuration.action) { configuration.label }
    }
}

extension Button where Label == DefaultButtonLabel {
    @preconcurrency nonisolated public init(role: ButtonRole, action: @escaping @MainActor () -> Void) {
        self.init(role: role, action: action) { DefaultButtonLabel(role: role) }
    }
}

nonisolated public struct DefaultButtonLabel: View {
    let role: ButtonRole

    nonisolated public var body: some View {
        if role == .close {
            Image(systemName: "xmark")
        } else if role == .cancel {
            Text("Cancel")
        } else if role == .destructive {
            Text("Delete")
        } else {
            Text("Done")
        }
    }
}

extension Button where Label == Text {
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Text(title) }
    }

    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Text(title) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Text(title) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Text(title) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Text(verbatim: String(localized: title)) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Text(verbatim: String(localized: title)) }
    }

}

extension Button where Label == SwiftUI.Label<Text, Image> {
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, systemImage: String, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Label(title, systemImage: systemImage) }
    }

    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, systemImage: String, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Label(title, systemImage: systemImage) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, systemImage: String, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Label(title, systemImage: systemImage) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, systemImage: String, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Label(title, systemImage: systemImage) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, systemImage: String, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(systemName: systemImage) }
        }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, systemImage: String, role: ButtonRole?,
        action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(systemName: systemImage) }
        }
    }

}

extension Button where Label == SwiftUI.Label<Text, Image> {
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, image: ImageResource, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Label(title, image: image) }
    }

    @preconcurrency nonisolated public init(
        _ title: LocalizedStringKey, image: ImageResource, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Label(title, image: image) }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, image: ImageResource, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) { Label { Text(title) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init<Title: StringProtocol>(
        _ title: Title, image: ImageResource, role: ButtonRole?, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) { Label { Text(title) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, image: ImageResource, action: @escaping @MainActor () -> Void
    ) {
        self.init(role: nil, action: action) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(image) }
        }
    }

    @_disfavoredOverload
    @preconcurrency nonisolated public init(
        _ title: LocalizedStringResource, image: ImageResource, role: ButtonRole?,
        action: @escaping @MainActor () -> Void
    ) {
        self.init(role: role, action: action) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(image) }
        }
    }

}

@preconcurrency @MainActor public protocol ButtonStyle {
    associatedtype Body: View
    typealias Configuration = ButtonStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

@preconcurrency @MainActor public protocol PrimitiveButtonStyle {
    associatedtype Body: View
    typealias Configuration = PrimitiveButtonStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct ButtonStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "button label", inputs) }
        }
    }

    public let role: ButtonRole?
    public let label: Label
    public let isPressed: Bool
}

public struct PrimitiveButtonStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "primitive button label", inputs) }
        }
    }

    public let role: ButtonRole?
    public let label: Label
    let action: @MainActor () -> Void

    public func trigger() { onMain { action() } }
}

private enum InstalledButtonStyle {
    case press(@MainActor (ButtonStyleConfiguration) -> AnyView)
    case primitive(@MainActor (PrimitiveButtonStyleConfiguration) -> AnyView)
}

private struct ButtonStyleSetting: EnvironmentKey {
    static let defaultValue: InstalledButtonStyle? = nil
}

private struct ButtonRepeatSetting: EnvironmentKey {
    static let defaultValue = ButtonRepeatBehavior.automatic
}

private struct ButtonSizingSetting: EnvironmentKey {
    static let defaultValue = ButtonSizing.automatic
}

private extension EnvironmentValues {
    var installedButtonStyle: InstalledButtonStyle? {
        get { self[ButtonStyleSetting.self] }
        set { self[ButtonStyleSetting.self] = newValue }
    }

    var installedButtonRepeat: ButtonRepeatBehavior {
        get { self[ButtonRepeatSetting.self] }
        set { self[ButtonRepeatSetting.self] = newValue }
    }

    var installedButtonSizing: ButtonSizing {
        get { self[ButtonSizingSetting.self] }
        set { self[ButtonSizingSetting.self] = newValue }
    }
}

extension EnvironmentValues {
    public var buttonRepeatBehavior: ButtonRepeatBehavior { return installedButtonRepeat }
    public var buttonSizing: ButtonSizing { return installedButtonSizing }
}

extension View {
    nonisolated public func buttonStyle<Style: ButtonStyle>(_ style: Style) -> some View {
        return environment(\.installedButtonStyle, .press { AnyView(style.makeBody(configuration: $0)) })
    }

    nonisolated public func buttonStyle<Style: PrimitiveButtonStyle>(_ style: Style) -> some View {
        return environment(\.installedButtonStyle, .primitive { AnyView(style.makeBody(configuration: $0)) })
    }

    nonisolated public func buttonRepeatBehavior(_ behavior: ButtonRepeatBehavior) -> some View {
        return environment(\.installedButtonRepeat, behavior)
    }

    nonisolated public func buttonSizing(_ sizing: ButtonSizing) -> some View {
        return environment(\.installedButtonSizing, sizing)
    }
}

private struct ButtonSurface<Label: View>: View {
    let label: Label
    let role: ButtonRole?
    let action: @MainActor () -> Void
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let button = view.value
            let installed = inputs.environment.installedButtonStyle
            var inside = inputs
            inside.environment.installedButtonStyle = nil
            func styled() -> _ViewOutputs {
                if case let .press(style) = installed {
                    let label = ButtonStyleConfiguration.Label(content: AnyView(button.label))
                    return make(PressableControl(action: button.action) { pressed in
                        style(.init(role: button.role, label: label, isPressed: pressed))
                    }, "button style", inside)
                }
                let label = PrimitiveButtonStyleConfiguration.Label(content: AnyView(button.label))
                let configuration = PrimitiveButtonStyleConfiguration(
                    role: button.role, label: label, action: button.action
                )
                if case let .primitive(style) = installed {
                    let body = inputs.node.reading { onMain { style(configuration) } }
                    return make(body, "primitive button style", inside)
                }
                return make(DefaultButtonStyle().makeBody(configuration: configuration), "default button style", inside)
            }
            let output = styled()
            guard inputs.environment.isEnabled, let shortcut = inside.environment[ButtonShortcutKey.self] else {
                return output
            }
            return output.addingShortcut(shortcut) { [weak node = inputs.node] in
                guard let node, !node.isGone, !node.isAway, node.environment.isEnabled else { return }
                button.action()
            }
        }
    }
}

private final class ButtonContact {
    var pressed = false
}

private final class ButtonAccessibility: UIView {
    var activate: (() -> Void)?
    override func accessibilityActivate() -> Bool {
        guard let activate else { return false }
        activate()
        return true
    }
}

struct PressableControl<Content: View>: View {
    let action: @MainActor () -> Void
    let content: @MainActor (Bool) -> Content
    typealias Body = Never

    init(action: @escaping @MainActor () -> Void, @ViewBuilder content: @escaping @MainActor (Bool) -> Content) {
        self.action = action
        self.content = content
    }

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let value = view.value
            let enabled = inputs.environment.isEnabled
            let contact = node.kept["button contact"] as? ButtonContact ?? ButtonContact()
            let accessibility = node.kept["button access"] as? ButtonAccessibility ?? ButtonAccessibility()
            node.kept["button contact"] = contact
            node.kept["button access"] = accessibility
            if !enabled { contact.pressed = false }
            accessibility.isUserInteractionEnabled = false
            accessibility.isAccessibilityElement = true
            accessibility.accessibilityTraits = enabled ? .button : [.button, .notEnabled]
            let activate: () -> Void = { [weak node] in
                guard let node, !node.isGone, node.environment.isEnabled else { return }
                node.updates.afterwards { [weak node] in
                    guard let node, !node.isGone else { return }
                    onMain { value.action() }
                }
            }
            accessibility.activate = enabled ? activate : nil
            let content = node.reading { value.content(contact.pressed) }
            let made = make(content, "pressable content", inputs)
            let setPressed: (Bool) -> Void = { [weak node] pressed in
                guard let node, contact.pressed != pressed else { return }
                contact.pressed = pressed
                node.becomeStale()
            }
            let repeats = inputs.environment.buttonRepeatBehavior == .enabled
            return made.gathering { parts in
                [layered(parts, .center).placed { place, look, host, draw in
                    draw(place, look, host)
                    host.show(accessibility, place.rectangle, look, inputs)
                    guard enabled, look.isTouchable else { return }
                    let rectangle = look.real(place.rectangle)
                    host.touchAreas.append(TouchArea(node: node, contains: { point in
                        return look.touchShape?(point, rectangle) ?? rectangle.holds(point)
                    }) {
                        return repeatingPress(repeats: repeats, setPressed: setPressed, activate: activate)
                    })
                }]
            }
        }
    }
}

private func repeatingPress(
    repeats: Bool, setPressed: @escaping (Bool) -> Void, activate: @escaping () -> Void
) -> ActiveTouch {
    var hasRepeated = false
    var nextRepeat = Double.infinity
    let press = ActiveTouch.press(down: { setPressed(true) }, up: {
        setPressed(false)
        if !hasRepeated { activate() }
    }, cancel: { setPressed(false) })
    guard repeats else { return press }
    return ActiveTouch(send: { sample in
        if sample.phase == .began { nextRepeat = sample.time + 0.5 }
        press.receive(sample)
        if press.isActive && sample.phase == .clock && sample.time >= nextRepeat {
            hasRepeated = true
            activate()
            nextRepeat = sample.time + 0.1
        }
        return press.isActive
    }, reset: { press.stop() })
}

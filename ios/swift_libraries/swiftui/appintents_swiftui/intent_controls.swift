// SwiftUI's side of intents: buttons and toggles that run one, and the accessibility actions that do.
//
// Used by apps and widgets with `Button(intent:)` and `Toggle(isOn:intent:)`.
// Uses AppIntents' runner and SwiftUI's own controls.
//
// Main parts, in order: running, buttons, toggles, and accessibility actions.

@_exported import AppIntents
@_exported import DeveloperToolsSupport
import Foundation
import SwiftUI

/// Runs an intent after a touch; what goes wrong has nowhere to be shown, so it is only logged.
private func run(_ intent: some AppIntent) {
    Task {
        do {
            _ = try await _gamebridgePerform(intent)
        } catch {
            NSLog("An intent started by a control failed: %@", "\(error)")
        }
    }
}

extension Button {
    nonisolated public init<I: AppIntent>(intent: I, @ViewBuilder label: () -> Label) {
        self.init(action: { run(intent) }, label: label)
    }

    nonisolated public init(role: ButtonRole?, intent: some AppIntent, @ViewBuilder label: () -> Label) {
        self.init(role: role, action: { run(intent) }, label: label)
    }
}

extension Button where Label == Text {
    nonisolated public init(_ titleKey: LocalizedStringKey, intent: some AppIntent) {
        self.init(intent: intent) { Text(titleKey) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public init(_ titleResource: LocalizedStringResource, intent: some AppIntent) {
        self.init(intent: intent) { Text(titleResource) }
    }

    @_disfavoredOverload
    nonisolated public init<S: StringProtocol>(_ title: S, intent: some AppIntent) {
        self.init(intent: intent) { Text(title) }
    }

    nonisolated public init(_ titleKey: LocalizedStringKey, role: ButtonRole?, intent: some AppIntent) {
        self.init(role: role, intent: intent) { Text(titleKey) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public init(_ titleResource: LocalizedStringResource, role: ButtonRole?, intent: some AppIntent) {
        self.init(role: role, intent: intent) { Text(titleResource) }
    }

    @_disfavoredOverload
    nonisolated public init(_ title: some StringProtocol, role: ButtonRole?, intent: some AppIntent) {
        self.init(role: role, intent: intent) { Text(title) }
    }
}

extension Button where Label == SwiftUI.Label<Text, Image> {
    nonisolated public init(
        _ titleKey: LocalizedStringKey, systemImage: String, role: ButtonRole? = nil, intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) { SwiftUI.Label(titleKey, systemImage: systemImage) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource, systemImage: String, role: ButtonRole? = nil,
        intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) {
            SwiftUI.Label {
                Text(titleResource)
            } icon: {
                Image(systemName: systemImage)
            }
        }
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: some StringProtocol, systemImage: String, role: ButtonRole? = nil, intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) { SwiftUI.Label(title, systemImage: systemImage) }
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey, image: ImageResource, role: ButtonRole? = nil, intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) {
            SwiftUI.Label {
                Text(titleKey)
            } icon: {
                Image(image)
            }
        }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource, image: ImageResource, role: ButtonRole? = nil,
        intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) {
            SwiftUI.Label {
                Text(titleResource)
            } icon: {
                Image(image)
            }
        }
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: some StringProtocol, image: ImageResource, role: ButtonRole? = nil, intent: some AppIntent
    ) {
        self.init(role: role, intent: intent) {
            SwiftUI.Label {
                Text(title)
            } icon: {
                Image(image)
            }
        }
    }
}

extension Toggle {
    nonisolated public init<I: AppIntent>(isOn: Bool, intent: I, @ViewBuilder label: () -> Label) {
        self.init(isOn: Binding(get: { isOn }, set: { _ in run(intent) }), label: label)
    }
}

extension Toggle where Label == Text {
    nonisolated public init(_ titleKey: LocalizedStringKey, isOn: Bool, intent: some AppIntent) {
        self.init(isOn: isOn, intent: intent) { Text(titleKey) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public init(_ titleResource: LocalizedStringResource, isOn: Bool, intent: some AppIntent) {
        self.init(isOn: isOn, intent: intent) { Text(titleResource) }
    }

    @_disfavoredOverload
    nonisolated public init<S: StringProtocol>(_ title: S, isOn: Bool, intent: some AppIntent) {
        self.init(isOn: isOn, intent: intent) { Text(title) }
    }
}

extension View {
    nonisolated public func accessibilityAction<I: AppIntent, Label: View>(
        intent: I, @ViewBuilder label: () -> Label
    ) -> some View {
        accessibilityAction(action: { run(intent) }, label: label)
    }

    nonisolated public func accessibilityAction<I: AppIntent>(
        _ actionKind: AccessibilityActionKind = .default, intent: I
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        accessibilityAction(actionKind) { run(intent) }
    }

    nonisolated public func accessibilityAction<I: AppIntent>(
        named name: Text, intent: I
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        accessibilityAction(named: name) { run(intent) }
    }

    nonisolated public func accessibilityAction<I: AppIntent>(
        named nameKey: LocalizedStringKey, intent: I
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        accessibilityAction(named: Text(nameKey)) { run(intent) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public func accessibilityAction<I: AppIntent>(
        named nameResource: LocalizedStringResource, intent: I
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAction(named: Text(nameResource), intent: intent)
    }

    @_disfavoredOverload
    nonisolated public func accessibilityAction<S: StringProtocol, I: AppIntent>(
        named name: S, intent: I
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        accessibilityAction(named: Text(name)) { run(intent) }
    }
}

extension ModifiedContent where Modifier == AccessibilityAttachmentModifier {
    nonisolated public func accessibilityAction<I: AppIntent>(
        _ actionKind: AccessibilityActionKind = .default, intent: I
    ) -> ModifiedContent<Content, Modifier> {
        accessibilityAction(actionKind) { run(intent) }
    }

    nonisolated public func accessibilityAction<I: AppIntent>(
        named name: Text, intent: I
    ) -> ModifiedContent<Content, Modifier> {
        accessibilityAction(named: name) { run(intent) }
    }

    nonisolated public func accessibilityAction<I: AppIntent>(
        named nameKey: LocalizedStringKey, intent: I
    ) -> ModifiedContent<Content, Modifier> {
        accessibilityAction(named: Text(nameKey)) { run(intent) }
    }

    @_alwaysEmitIntoClient @_disfavoredOverload
    nonisolated public func accessibilityAction<I: AppIntent>(
        named nameResource: LocalizedStringResource, intent: I
    ) -> ModifiedContent<Content, Modifier> {
        return accessibilityAction(named: Text(nameResource), intent: intent)
    }

    @_disfavoredOverload
    nonisolated public func accessibilityAction<S: StringProtocol, I: AppIntent>(
        named name: S, intent: I
    ) -> ModifiedContent<Content, Modifier> {
        accessibilityAction(named: Text(name)) { run(intent) }
    }
}

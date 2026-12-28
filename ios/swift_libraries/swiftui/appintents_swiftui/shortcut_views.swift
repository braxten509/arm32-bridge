// The views that lead a person to Siri and the Shortcuts app.
//
// Used by apps that advertise their shortcuts.
// Uses SwiftUI. Neither Siri nor the Shortcuts app is on this phone: the tip stays empty, the link only tells the app.
//
// Main parts, in order: the link to the Shortcuts app, Siri's tip, and their styles.

import AppIntents
import SwiftUI

public struct ShortcutsLinkStyle {
    let name: String

    public static let automatic = ShortcutsLinkStyle(name: "automatic")
    public static let automaticOutline = ShortcutsLinkStyle(name: "automaticOutline")
    public static let light = ShortcutsLinkStyle(name: "light")
    public static let lightOutline = ShortcutsLinkStyle(name: "lightOutline")
    public static let dark = ShortcutsLinkStyle(name: "dark")
    public static let darkOutline = ShortcutsLinkStyle(name: "darkOutline")
}

public struct SiriTipViewStyle {
    let name: String

    public static let automatic = SiriTipViewStyle(name: "automatic")
    public static let light = SiriTipViewStyle(name: "light")
    public static let dark = SiriTipViewStyle(name: "dark")
}

@MainActor public struct ShortcutsLink: View {
    let action: () -> Void

    @MainActor public init(action: @escaping () -> Void = {}) { self.action = action }

    @MainActor public var body: some View {
        Button(action: action) { Text("Shortcuts") }
    }
}

@MainActor public struct SiriTipView: View {
    nonisolated public init<Intent: AppIntent>(intent: Intent, isVisible: Binding<Bool>? = nil) {}

    @MainActor public var body: some View { EmptyView() }
}

extension ShortcutsLink: Sendable {}
extension SiriTipView: Sendable {}

extension View {
    nonisolated public func shortcutsLinkStyle(_ style: ShortcutsLinkStyle) -> some View { self }

    nonisolated public func siriTipViewStyle(_ style: SiriTipViewStyle) -> some View { self }
}

extension View {
    nonisolated public func onAppIntentExecution<I: TargetContentProvidingIntent>(
        _ intent: I.Type = I.self, perform action: @escaping @MainActor (I) -> Void
    ) -> some View {
        self
    }
}

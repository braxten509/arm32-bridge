// Keeps touch bar settings on views shared with a Mac app.
//
// Used by app views that declare separately hosted touch bar content.
// Uses environment modifiers to carry settings through the view tree.
//
// Main parts, in order: touch bar content, item settings, and view methods.

public struct TouchBar<Content: View> {
    let id: String?
    let content: Content

    public init(@ViewBuilder content: () -> Content) { (id, self.content) = (nil, content()) }
    public init(id: String, @ViewBuilder content: () -> Content) { (self.id, self.content) = (id, content()) }
}

public enum TouchBarItemPresence: Sendable {
    case required(String), optional(String), `default`(String)
}

private struct TouchBarSetting: EnvironmentKey { static let defaultValue: Any? = nil }
private struct TouchBarPresenceSetting: EnvironmentKey { static let defaultValue: TouchBarItemPresence? = nil }
private struct TouchBarPrincipalSetting: EnvironmentKey { static let defaultValue = false }
private struct TouchBarLabelSetting: EnvironmentKey { static let defaultValue: Text? = nil }

extension View {
    nonisolated public func touchBar<Content: View>(_ touchBar: TouchBar<Content>) -> some View {
        return environment(\.[setting: SettingKind<TouchBarSetting>()], touchBar)
    }

    nonisolated public func touchBar<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        return touchBar(TouchBar(content: content))
    }

    nonisolated public func touchBarItemPresence(_ presence: TouchBarItemPresence) -> some View {
        return environment(\.[setting: SettingKind<TouchBarPresenceSetting>()], presence)
    }

    nonisolated public func touchBarItemPrincipal(_ principal: Bool = true) -> some View {
        return environment(\.[setting: SettingKind<TouchBarPrincipalSetting>()], principal)
    }

    nonisolated public func touchBarCustomizationLabel(_ label: Text) -> some View {
        return environment(\.[setting: SettingKind<TouchBarLabelSetting>()], label)
    }
}

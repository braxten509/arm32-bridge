// Sets the colors and appearance requested by a view.
//
// Used by views that provide a local or screen-wide color scheme.
// Uses the environment, presentation preferences, and UIKit traits.
//
// Main parts, in order: preference, trait conversion, and view modifiers.

import Foundation
import UIKit

public struct PreferredColorSchemeKey: PreferenceKey {
    public typealias Value = ColorScheme?
    public static var _isReadableByHost: Bool { return true }

    public static func reduce(value: inout Value, nextValue: () -> Value) {
        if value == nil { value = nextValue() }
    }
}

extension ColorScheme {
    public init?(_ style: UIUserInterfaceStyle) {
        switch style {
        case .light: self = .light
        case .dark: self = .dark
        default: return nil
        }
    }

    var interfaceStyle: UIUserInterfaceStyle { return self == .dark ? .dark : .light }
}

extension ColorSchemeContrast {
    public init?(_ contrast: UIAccessibilityContrast) {
        switch contrast {
        case .normal: self = .standard
        case .high: self = .increased
        default: return nil
        }
    }
}

extension View {
    nonisolated public func accentColor(_ accentColor: Color?) -> some View { return tint(accentColor) }

    nonisolated public func colorScheme(_ colorScheme: ColorScheme) -> some View {
        return environment(\.colorScheme, colorScheme)
    }

    nonisolated public func preferredColorScheme(_ colorScheme: ColorScheme?) -> some View {
        return preference(key: PreferredColorSchemeKey.self, value: colorScheme)
    }

    nonisolated public func help(_ text: Text) -> some View {
        return accessibilityAttachment(element: false) { view in
            let environment = EnvironmentValues()
            view.accessibilityHint = text.runs(environment, TextRunStyle(environment), Date()).string
        }
    }
    nonisolated public func help(_ textKey: LocalizedStringKey) -> some View { return help(Text(textKey)) }
    nonisolated public func help<Label: StringProtocol>(_ text: Label) -> some View {
        return help(Text(verbatim: String(text)))
    }

    nonisolated public func replaceDisabled(_ isDisabled: Bool = true) -> some View {
        return environment(\.isEnabled, !isDisabled)
    }
}

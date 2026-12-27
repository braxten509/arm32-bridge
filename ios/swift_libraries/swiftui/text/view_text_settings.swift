// Applies text size and paragraph settings to views below a modifier.
//
// Used by view-wide text and line height modifiers.
// Uses environment settings read by text layout and shaping.
//
// Main parts, in order: settings, then the view modifiers.

import CoreGraphics
import CoreText
import Foundation

struct ViewTextScaleKey: EnvironmentKey { static let defaultValue: CGFloat = 1 }
struct ViewLineHeightKey: EnvironmentKey { static let defaultValue: AttributedString.LineHeight? = nil }
struct ViewWritingDirectionKey: EnvironmentKey {
    static let defaultValue = Text.WritingDirectionStrategy.default
}

extension View {
    nonisolated public func textScale(_ scale: Text.Scale, isEnabled: Bool = true) -> some View {
        return modifier(_EnvironmentKeyTransformModifier(keyPath: \.[setting: SettingKind<ViewTextScaleKey>()]) {
            if isEnabled { $0 = scale.amount }
        })
    }

    nonisolated public func lineHeight(_ lineHeight: AttributedString.LineHeight?) -> some View {
        return environment(\.[setting: SettingKind<ViewLineHeightKey>()], lineHeight)
    }

    public func _lineHeightMultiple(_ multiple: CGFloat) -> some View {
        return lineHeight(.multiple(factor: multiple))
    }

    nonisolated public func writingDirection(strategy: Text.WritingDirectionStrategy) -> some View {
        return environment(\.[setting: SettingKind<ViewWritingDirectionKey>()], strategy)
    }
}

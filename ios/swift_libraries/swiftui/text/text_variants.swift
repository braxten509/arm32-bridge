// Lets text choose how its language, alignment and scale are applied.
//
// Used by Text and views that align several lines.
// Uses text run attributes and the environment.
//
// Main parts, in order: language choice, text scale, and alignment strategy.

import CoreGraphics
import Foundation

public struct TypesettingLanguage: Equatable, Sendable {
    let identifier: String?
    public static let automatic = Self(identifier: nil)
}

extension Text {
    public struct Scale: Hashable, Sendable {
        let amount: CGFloat
        public static let `default` = Self(amount: 1)
        public static let secondary = Self(amount: 0.85)
    }

    public struct AlignmentStrategy: Hashable, Sendable {
        let usesWritingDirection: Bool
        public static let layoutBased = Self(usesWritingDirection: false)
        public static let writingDirectionBased = Self(usesWritingDirection: true)
        public static let `default` = writingDirectionBased
    }

    public struct WritingDirectionStrategy: Hashable, Sendable {
        let usesContent: Bool
        public static let layoutBased = Self(usesContent: false)
        public static let contentBased = Self(usesContent: true)
        public static let `default` = contentBased
    }

    public func customAttribute<Attribute: TextAttribute>(_ value: Attribute) -> Text {
        adding(.custom(textAttributeName(Attribute.self), AnyHashable(value)))
    }
    public func textScale(_ scale: Scale, isEnabled: Bool = true) -> Text {
        adding(.scale(isEnabled ? scale.amount : 1))
    }
    public func typesettingLanguage(_ language: TypesettingLanguage, isEnabled: Bool = true) -> Text {
        isEnabled ? adding(.language(language.identifier)) : self
    }
    nonisolated public func _stylisticAlternative(_ alternative: Font._StylisticAlternative) -> Text {
        adding(.alternative(alternative))
    }
}

private struct TextAlignmentStrategyKey: EnvironmentKey { static let defaultValue = Text.AlignmentStrategy.default }

extension EnvironmentValues {
    var textAlignmentStrategy: Text.AlignmentStrategy {
        get { self[TextAlignmentStrategyKey.self] }
        set { self[TextAlignmentStrategyKey.self] = newValue }
    }
}

extension View {
    nonisolated public func multilineTextAlignment(strategy: Text.AlignmentStrategy) -> some View {
        environment(\.textAlignmentStrategy, strategy)
    }
}

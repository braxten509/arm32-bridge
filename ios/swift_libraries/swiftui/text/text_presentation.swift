// Adjusts text to the language, size and appearance of its surroundings.
//
// Used by localized text, labels, and views that align with text.
// Uses the text environment and the usual view sizing rules.
//
// Main parts, in order: variants, language, scaled metrics, and baseline spacing.

import CoreGraphics
import Foundation
import UIKit

public protocol TextVariantPreference {
    var _preference: _TextVariantPreference<Self> { get }
}

public struct _TextVariantPreference<Preference: TextVariantPreference>: Sendable {
    let followsWidth: Bool
}

public struct FixedTextVariant: TextVariantPreference, Sendable {
    public var _preference: _TextVariantPreference<Self> { .init(followsWidth: false) }
}

public struct SizeDependentTextVariant: TextVariantPreference, Sendable {
    public var _preference: _TextVariantPreference<Self> { .init(followsWidth: true) }
}

extension TextVariantPreference where Self == FixedTextVariant {
    public static var fixed: Self { Self() }
}
extension TextVariantPreference where Self == SizeDependentTextVariant {
    public static var sizeDependent: Self { Self() }
}

private struct TextVariantKey: EnvironmentKey { static let defaultValue = false }
private struct TextVariantWidthKey: EnvironmentKey { static let defaultValue: Int? = nil }
private struct TypesettingLanguageKey: EnvironmentKey { static let defaultValue = TypesettingLanguage.automatic }

extension EnvironmentValues {
    var textUsesWidthVariant: Bool {
        get { self[TextVariantKey.self] }
        set { self[TextVariantKey.self] = newValue }
    }
    var textVariantWidth: Int? {
        get { self[TextVariantWidthKey.self] }
        set { self[TextVariantWidthKey.self] = newValue }
    }
    var typesettingLanguage: TypesettingLanguage {
        get { self[TypesettingLanguageKey.self] }
        set { self[TypesettingLanguageKey.self] = newValue }
    }
}

extension Text {
    public func textVariant<V: TextVariantPreference>(_ preference: V) -> some View {
        environment(\.textUsesWidthVariant, preference._preference.followsWidth)
    }

    public func typesettingLanguage(_ language: Locale.Language, isEnabled: Bool = true) -> Text {
        typesettingLanguage(.explicit(language), isEnabled: isEnabled)
    }

    nonisolated public func foregroundStyle<S: ShapeStyle>(_ style: S) -> Text {
        if let color = style as? Color { return foregroundColor(color) }
        return adding(.foreground(AnyShapeStyle(style).storage))
    }
}

extension View {
    nonisolated public func typesettingLanguage(_ language: TypesettingLanguage, isEnabled: Bool = true) -> some View {
        modifier(_EnvironmentKeyTransformModifier(keyPath: \.typesettingLanguage) {
            if isEnabled { $0 = language }
        })
    }

    nonisolated public func typesettingLanguage(_ language: Locale.Language, isEnabled: Bool = true) -> some View {
        typesettingLanguage(.explicit(language), isEnabled: isEnabled)
    }
}

extension TypesettingLanguage {
    public static func explicit(_ language: Locale.Language) -> TypesettingLanguage {
        Self(identifier: language.maximalIdentifier)
    }
}

@propertyWrapper public struct _ScaledValue: DynamicProperty {
    @ScaledMetric private var metric: CGFloat

    public init(wrappedValue: CGFloat, textStyle: Font.TextStyle = .body) {
        _metric = ScaledMetric(wrappedValue: wrappedValue, relativeTo: textStyle)
    }

    public var wrappedValue: CGFloat { metric }
}

@frozen public struct _TextBaselineRelativeSpacer: View, Sendable {
    public var minLength: CGFloat?
    public init(minLength: CGFloat? = nil) { self.minLength = minLength }
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        var made = make(Spacer(minLength: view.value.minLength), "baseline spacer", inputs)
        made = made.changing { item in
            var item = item
            let saved = item.guide
            item.guide = { key, size in
                if key == VerticalAlignment.firstTextBaseline.key { return 0 }
                return saved(key, size)
            }
            return item
        }
        return made
    }
}

nonisolated public struct _SymmetricallyScaledText: View {
    public var source: Text
    public var reference: Text

    nonisolated public init(source: Text, reference: Text) {
        (self.source, self.reference) = (source, reference)
    }

    public typealias Body = Never

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let source = make(value.source, "source", inputs)
        let reference = make(value.reference, "reference", inputs)
        guard let referenceItem = reference.items().first else { return source }
        return source.changing { item in
            item.changed(size: { offer, item in
                let sourceSize = item.size(offer)
                let referenceSize = referenceItem.size(offer)
                return CGSize(width: max(sourceSize.width, referenceSize.width),
                              height: max(sourceSize.height, referenceSize.height))
            }, place: { place, item in
                let size = item.size(place.offer)
                let bounds = place.rectangle
                let rectangle = CGRect(
                    bounds.left + (bounds.size.width - size.width) / 2,
                    bounds.top + (bounds.size.height - size.height) / 2, size.width, size.height)
                return Place(rectangle, place.offer)
            })
        }
    }
}

@frozen public struct PlaceholderTextShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { Color(uiColor: .placeholderText)._apply(to: &shape) }
}

extension ShapeStyle where Self == PlaceholderTextShapeStyle {
    public static var placeholder: Self { Self() }
}

extension NSUnderlineStyle {
    public init(_ lineStyle: Text.LineStyle) { self.init(rawValue: lineStyle.rawValue) }
}

extension UIContentSizeCategory {
    public init(_ sizeCategory: ContentSizeCategory?) { self = sizeCategory?.size.uiCategory ?? .unspecified }
    public init(_ dynamicTypeSize: DynamicTypeSize?) { self = dynamicTypeSize?.uiCategory ?? .unspecified }
}

extension LegibilityWeight {
    public init?(_ uiLegibilityWeight: UILegibilityWeight) {
        switch uiLegibilityWeight {
        case .regular: self = .regular
        case .bold: self = .bold
        default: return nil
        }
    }
}

extension UILegibilityWeight {
    public init(_ legibilityWeight: LegibilityWeight?) {
        switch legibilityWeight {
        case .regular?: self = .regular
        case .bold?: self = .bold
        case nil: self = .unspecified
        }
    }
}

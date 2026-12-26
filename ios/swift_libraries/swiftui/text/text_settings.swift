// Text settings inherited from the surrounding views.
//
// Used by Text, Font, Image and program views.
// Uses the shared environment and UIKit's text size categories.
//
// Main parts, in order: text size categories, the environment, and view modifiers.

import CoreGraphics
import UIKit

public enum DynamicTypeSize: Hashable, Comparable, CaseIterable, Sendable {
    case xSmall, small, medium, large, xLarge, xxLarge, xxxLarge
    case accessibility1, accessibility2, accessibility3, accessibility4, accessibility5

    private static let categories: [UIContentSizeCategory] = [
        .extraSmall, .small, .medium, .large, .extraLarge, .extraExtraLarge, .extraExtraExtraLarge,
        .accessibilityMedium, .accessibilityLarge, .accessibilityExtraLarge,
        .accessibilityExtraExtraLarge, .accessibilityExtraExtraExtraLarge,
    ]
    var position: Int { Self.allCases.firstIndex(of: self) ?? 3 }
    var uiCategory: UIContentSizeCategory { Self.categories[position] }
    public var isAccessibilitySize: Bool { position >= 7 }
    public static func < (lhs: Self, rhs: Self) -> Bool { lhs.position < rhs.position }
    public init?(_ uiSizeCategory: UIContentSizeCategory) {
        guard let position = Self.categories.firstIndex(of: uiSizeCategory) else { return nil }
        self = Self.allCases[position]
    }
}

public enum ContentSizeCategory: Hashable, CaseIterable, Sendable {
    case extraSmall, small, medium, large, extraLarge, extraExtraLarge, extraExtraExtraLarge
    case accessibilityMedium, accessibilityLarge, accessibilityExtraLarge
    case accessibilityExtraExtraLarge, accessibilityExtraExtraExtraLarge

    var size: DynamicTypeSize { DynamicTypeSize.allCases[Self.allCases.firstIndex(of: self) ?? 3] }
    public var isAccessibilityCategory: Bool { size.isAccessibilitySize }
    public init?(_ uiSizeCategory: UIContentSizeCategory) {
        guard let size = DynamicTypeSize(uiSizeCategory) else { return nil }
        self = Self.allCases[size.position]
    }

    public static func < (lhs: Self, rhs: Self) -> Bool { lhs.size < rhs.size }
    public static func <= (lhs: Self, rhs: Self) -> Bool { lhs.size <= rhs.size }
    public static func > (lhs: Self, rhs: Self) -> Bool { lhs.size > rhs.size }
    public static func >= (lhs: Self, rhs: Self) -> Bool { lhs.size >= rhs.size }
}

@propertyWrapper
public struct ScaledMetric<Value: BinaryFloatingPoint>: DynamicProperty {
    @Environment(\.dynamicTypeSize) private var size
    private let value: Value
    private let style: Font.TextStyle

    public init(wrappedValue: Value, relativeTo textStyle: Font.TextStyle) {
        value = wrappedValue
        style = textStyle
    }
    public init(wrappedValue: Value) { self.init(wrappedValue: wrappedValue, relativeTo: .body) }
    public var wrappedValue: Value { value * Value(style.size(at: size) / max(style.standardSize, 1)) }
}

public enum TextAlignment: Hashable, CaseIterable, Sendable {
    case leading, center, trailing
}

public enum LegibilityWeight: Hashable, Sendable { case regular, bold }

public struct RedactionReasons: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let placeholder = Self(rawValue: 1)
    public static let privacy = Self(rawValue: 2)
    public static let invalidated = Self(rawValue: 4)
}

struct TextSettings {
    var minimumLines = 0
    var weight: Font.Weight?
    var design: Font.Design?
    var width: Font.Width?
    var italic = false
    var digits = false
    var kerning: CGFloat?
    var tracking: CGFloat?
    var baseline: CGFloat = 0
    var color: Color?
    var underline: Text.LineStyle?
    var strike: Text.LineStyle?
    var privateContent = false
}

private struct FontKey: EnvironmentKey { static let defaultValue: Font? = nil }
private struct TextSizeKey: EnvironmentKey {
    static var defaultValue: DynamicTypeSize {
        DynamicTypeSize(UITraitCollection.current.preferredContentSizeCategory) ?? .large
    }
}
private struct TextSettingsKey: EnvironmentKey { static let defaultValue = TextSettings() }
private struct AlignmentKeyForText: EnvironmentKey { static let defaultValue = TextAlignment.leading }
private struct TextLimitKey: EnvironmentKey { static let defaultValue: Int? = nil }
private struct TextSpacingKey: EnvironmentKey { static let defaultValue: CGFloat = 0 }
private struct TextScaleKey: EnvironmentKey { static let defaultValue: CGFloat = 1 }
private struct TighteningKey: EnvironmentKey { static let defaultValue = false }
private struct TruncationKey: EnvironmentKey { static let defaultValue = Text.TruncationMode.tail }
private struct RedactionKey: EnvironmentKey { static let defaultValue: RedactionReasons = [] }
private struct TextCaseKey: EnvironmentKey { static let defaultValue: Text.Case? = nil }
private struct LegibilityKey: EnvironmentKey { static let defaultValue: LegibilityWeight? = nil }

extension EnvironmentValues {
    var textSettings: TextSettings {
        get { self[TextSettingsKey.self] }
        set { self[TextSettingsKey.self] = newValue }
    }
    public var font: Font? {
        get { self[FontKey.self] }
        set { self[FontKey.self] = newValue }
    }
    public var dynamicTypeSize: DynamicTypeSize {
        get { self[TextSizeKey.self] }
        set { self[TextSizeKey.self] = newValue }
    }
    public var sizeCategory: ContentSizeCategory {
        get { ContentSizeCategory.allCases[dynamicTypeSize.position] }
        set { dynamicTypeSize = newValue.size }
    }
    public var fontResolutionContext: Font.Context { Font.Context(size: dynamicTypeSize) }
    public var legibilityWeight: LegibilityWeight? {
        get { self[LegibilityKey.self] }
        set { self[LegibilityKey.self] = newValue }
    }
    public var multilineTextAlignment: TextAlignment {
        get { self[AlignmentKeyForText.self] }
        set { self[AlignmentKeyForText.self] = newValue }
    }
    public var lineLimit: Int? {
        get { self[TextLimitKey.self] }
        set { self[TextLimitKey.self] = newValue }
    }
    public var lineSpacing: CGFloat {
        get { self[TextSpacingKey.self] }
        set { self[TextSpacingKey.self] = newValue }
    }
    public var minimumScaleFactor: CGFloat {
        get { self[TextScaleKey.self] }
        set { self[TextScaleKey.self] = newValue }
    }
    public var allowsTightening: Bool {
        get { self[TighteningKey.self] }
        set { self[TighteningKey.self] = newValue }
    }
    public var truncationMode: Text.TruncationMode {
        get { self[TruncationKey.self] }
        set { self[TruncationKey.self] = newValue }
    }
    public var redactionReasons: RedactionReasons {
        get { self[RedactionKey.self] }
        set { self[RedactionKey.self] = newValue }
    }
    public var textCase: Text.Case? {
        get { self[TextCaseKey.self] }
        set { self[TextCaseKey.self] = newValue }
    }
}

extension View {
    nonisolated public func font(_ font: Font?) -> some View { environment(\.font, font) }
    nonisolated public func fontWeight(_ weight: Font.Weight?) -> some View {
        environment(\.textSettings.weight, weight)
    }
    nonisolated public func fontDesign(_ design: Font.Design?) -> some View {
        environment(\.textSettings.design, design)
    }
    nonisolated public func fontWidth(_ width: Font.Width?) -> some View {
        environment(\.textSettings.width, width)
    }
    nonisolated public func bold(_ isActive: Bool = true) -> some View { fontWeight(isActive ? .bold : nil) }
    nonisolated public func italic(_ isActive: Bool = true) -> some View {
        environment(\.textSettings.italic, isActive)
    }
    nonisolated public func monospaced(_ isActive: Bool = true) -> some View {
        fontDesign(isActive ? .monospaced : nil)
    }
    nonisolated public func monospacedDigit() -> some View { environment(\.textSettings.digits, true) }
    nonisolated public func kerning(_ kerning: CGFloat) -> some View { environment(\.textSettings.kerning, kerning) }
    nonisolated public func tracking(_ tracking: CGFloat) -> some View {
        environment(\.textSettings.tracking, tracking)
    }
    nonisolated public func baselineOffset(_ offset: CGFloat) -> some View {
        environment(\.textSettings.baseline, offset)
    }
    nonisolated public func dynamicTypeSize(_ size: DynamicTypeSize) -> some View {
        environment(\.dynamicTypeSize, size)
    }
    nonisolated public func dynamicTypeSize<Range: RangeExpression>(_ range: Range) -> some View
    where Range.Bound == DynamicTypeSize {
        modifier(
            _EnvironmentKeyTransformModifier(keyPath: \.dynamicTypeSize) { size in
                guard !range.contains(size) else { return }
                let allowed = DynamicTypeSize.allCases.filter { range.contains($0) }
                if let first = allowed.first, let last = allowed.last { size = min(max(size, first), last) }
            })
    }
    nonisolated public func lineLimit(_ number: Int?) -> some View {
        environment(\.lineLimit, number).environment(\.textSettings.minimumLines, 0)
    }
    nonisolated public func lineLimit(_ limit: ClosedRange<Int>) -> some View {
        environment(\.lineLimit, limit.upperBound).environment(\.textSettings.minimumLines, limit.lowerBound)
    }
    nonisolated public func lineLimit(_ limit: PartialRangeFrom<Int>) -> some View {
        environment(\.lineLimit, nil).environment(\.textSettings.minimumLines, limit.lowerBound)
    }
    nonisolated public func lineLimit(_ limit: PartialRangeThrough<Int>) -> some View { lineLimit(limit.upperBound) }
    nonisolated public func lineLimit(_ limit: Int, reservesSpace: Bool) -> some View {
        environment(\.lineLimit, limit).environment(\.textSettings.minimumLines, reservesSpace ? limit : 0)
    }
    nonisolated public func lineSpacing(_ lineSpacing: CGFloat) -> some View {
        environment(\.lineSpacing, lineSpacing)
    }
    nonisolated public func multilineTextAlignment(_ alignment: TextAlignment) -> some View {
        environment(\.multilineTextAlignment, alignment)
    }
    nonisolated public func minimumScaleFactor(_ factor: CGFloat) -> some View {
        environment(\.minimumScaleFactor, factor)
    }
    nonisolated public func allowsTightening(_ flag: Bool) -> some View { environment(\.allowsTightening, flag) }
    nonisolated public func truncationMode(_ mode: Text.TruncationMode) -> some View {
        environment(\.truncationMode, mode)
    }
    nonisolated public func textCase(_ textCase: Text.Case?) -> some View { environment(\.textCase, textCase) }
    nonisolated public func redacted(reason: RedactionReasons) -> some View {
        modifier(_EnvironmentKeyTransformModifier(keyPath: \.redactionReasons) { $0.formUnion(reason) })
    }
    nonisolated public func unredacted() -> some View { environment(\.redactionReasons, []) }
    nonisolated public func privacySensitive(_ sensitive: Bool = true) -> some View {
        environment(\.textSettings.privateContent, sensitive)
    }
    nonisolated public func underline(
        _ isActive: Bool = true, pattern: Text.LineStyle.Pattern = .solid, color: Color? = nil
    ) -> some View {
        environment(\.textSettings.underline, isActive ? Text.LineStyle(pattern: pattern, color: color) : nil)
    }
    nonisolated public func strikethrough(
        _ isActive: Bool = true, pattern: Text.LineStyle.Pattern = .solid, color: Color? = nil
    ) -> some View {
        environment(\.textSettings.strike, isActive ? Text.LineStyle(pattern: pattern, color: color) : nil)
    }
}

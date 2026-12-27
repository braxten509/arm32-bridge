// Applies styles stored in attributed strings to the same runs as ordinary text.
//
// Used by Text, formatted values, and localized interpolation.
// Uses the Foundation attribute system and UIKit drawing values.
//
// Main parts, in order: attribute keys, text storage, and run conversion.

import Accessibility
import CoreGraphics
import CoreText
import Foundation
import UIKit

extension AttributeScopes {
    public var swiftUI: SwiftUIAttributes.Type { SwiftUIAttributes.self }

    public struct SwiftUIAttributes: AttributeScope {
        public let font: FontAttribute
        public let foregroundColor: ForegroundColorAttribute
        public let backgroundColor: BackgroundColorAttribute
        public let strikethroughStyle: StrikethroughStyleAttribute
        public let underlineStyle: UnderlineStyleAttribute
        public let kern: KerningAttribute
        public let tracking: TrackingAttribute
        public let baselineOffset: BaselineOffsetAttribute
        public let alignment: CoreTextAttributes.TextAlignmentAttribute
        public let lineHeight: CoreTextAttributes.LineHeightAttribute
        public let adaptiveImageGlyph: AdaptiveImageGlyphAttribute
        public let accessibility: AccessibilityAttributes
        public let foundation: FoundationAttributes

        @frozen public enum FontAttribute: AttributedStringKey, Sendable {
            public typealias Value = Font
            public static let name = "SwiftUI.Font"
        }

        @frozen public enum ForegroundColorAttribute: AttributedStringKey, Sendable {
            public typealias Value = Color
            public static let name = "SwiftUI.ForegroundColor"
        }

        @frozen public enum BackgroundColorAttribute: AttributedStringKey, Sendable {
            public typealias Value = Color
            public static let name = "SwiftUI.BackgroundColor"
        }

        @frozen public enum StrikethroughStyleAttribute: AttributedStringKey, Sendable {
            public typealias Value = Text.LineStyle
            public static let name = "SwiftUI.StrikethroughStyle"
        }

        @frozen public enum UnderlineStyleAttribute: AttributedStringKey, Sendable {
            public typealias Value = Text.LineStyle
            public static let name = "SwiftUI.UnderlineStyle"
        }

        @frozen public enum KerningAttribute: CodableAttributedStringKey, Sendable {
            public typealias Value = CGFloat
            public static let name = "SwiftUI.Kern"
        }

        @frozen public enum TrackingAttribute: CodableAttributedStringKey, Sendable {
            public typealias Value = CGFloat
            public static let name = "SwiftUI.Tracking"
        }

        @frozen public enum BaselineOffsetAttribute: CodableAttributedStringKey, Sendable {
            public typealias Value = CGFloat
            public static let name = "SwiftUI.BaselineOffset"
        }

        @frozen public enum AdaptiveImageGlyphAttribute: AttributedStringKey, Sendable {
            public typealias Value = AttributedString.AdaptiveImageGlyph
            public static let name = "CTAdaptiveImageProvider"
            nonisolated(unsafe) public static var inheritedByAddedText = false
            public static var runBoundaries: AttributedString.AttributeRunBoundaries? { .character("\u{FFFC}") }
        }
    }
}

extension AttributeDynamicLookup {
    public subscript<T: AttributedStringKey>(
        dynamicMember keyPath: KeyPath<AttributeScopes.SwiftUIAttributes, T>
    ) -> T {
        self[T.self]
    }
}

private final class AttributedText: AnyTextStorage {
    let content: AttributedString
    init(_ content: AttributedString) { self.content = content }
    override var debugDescription: String { String(content.characters) }
    override func matches(_ other: AnyTextStorage) -> Bool { content == (other as? AttributedText)?.content }
    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        attributedRuns(content, environment, style, now)
    }
}

extension Text {
    public init(_ attributedContent: AttributedString) { self.init(storage: AttributedText(attributedContent)) }
}

func attributedRuns(
    _ content: AttributedString, _ environment: EnvironmentValues, _ inherited: TextRunStyle, _ now: Date
) -> NSAttributedString {
    typealias Keys = AttributeScopes.SwiftUIAttributes
    let result = NSMutableAttributedString(string: "")
    for run in content.runs {
        var style = inherited
        let intent = run.inlinePresentationIntent ?? []
        if intent.contains(.code) { style.settings.design = .monospaced }
        if intent.contains(.stronglyEmphasized) { style.settings.weight = .bold }
        if intent.contains(.emphasized) { style.settings.italic = true }
        if intent.contains(.strikethrough) { style.strike = .single }
        if let font = run[Keys.FontAttribute.self] { style.font = font }
        if let offset = run[Keys.BaselineOffsetAttribute.self] { style.settings.baseline = offset }
        if let kern = run[Keys.KerningAttribute.self] { style.settings.kerning = kern }
        if let tracking = run[Keys.TrackingAttribute.self] { style.settings.tracking = tracking }
        if let underline = run[Keys.UnderlineStyleAttribute.self] { style.underline = underline }
        if let strike = run[Keys.StrikethroughStyleAttribute.self] { style.strike = strike }
        if let color = run[Keys.ForegroundColorAttribute.self] {
            style.settings.color = color
            style.foreground = nil
        } else if run.link != nil && style.settings.color == nil && style.foreground == nil {
            style.settings.color = .accentColor
        }
        let words = String(content[run.range].characters)
        var attributes = style.attributes(environment)
        if let color = run[Keys.BackgroundColorAttribute.self] {
            attributes[.backgroundColor] = color.provider.uiColor(environment)
        }
        if let link = run.link { attributes[.link] = link }
        if let glyph = run[Keys.AdaptiveImageGlyphAttribute.self] {
            attributes[NSAttributedString.Key(Keys.AdaptiveImageGlyphAttribute.name)] = glyph
        }
        if let alignment = run[AttributeScopes.CoreTextAttributes.TextAlignmentAttribute.self] {
            attributes[textParagraphAlignment] = alignment
        }
        if let lineHeight = run[AttributeScopes.CoreTextAttributes.LineHeightAttribute.self] {
            attributes[textParagraphHeight] = lineHeight
        }
        result.append(NSAttributedString(string: style.cased(words, environment), attributes: attributes))
    }
    return result
}

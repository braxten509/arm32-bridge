// Text values keep their original words and apply styling when shown.
//
// Used by program views, labels and localized text.
// Uses Font and UIKit attributes to prepare each run for drawing.
//
// Main parts, in order: storage, modifiers, text styles, and attributed runs.

import CoreGraphics
import Foundation
import UIKit

@usableFromInline
package class AnyTextStorage {
    @usableFromInline package var debugDescription: String { String(describing: type(of: self)) }
    func matches(_ other: AnyTextStorage) -> Bool { self === other }
    func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        NSAttributedString(string: debugDescription, attributes: style.attributes(environment))
    }
    var changesWithTime: Bool { false }
    var localizationInfo: _LocalizationInfo { .none }
}

@usableFromInline
package class AnyTextModifier {
    let change: TextRunChange
    init(_ change: TextRunChange) { self.change = change }
}

enum TextRunChange: Equatable {
    case italic(Bool), design(Font.Design?), width(Font.Width?), digits
    case underline(Text.LineStyle?), strike(Text.LineStyle?)
    case accessibility(Text), scale(CGFloat)
    case custom(String, AnyHashable)
    case language(String?)
    case foreground(AnyShapeStyle.Storage)
    case alternative(Font._StylisticAlternative)
    case heading(AccessibilityHeadingLevel)
    case accessibilityType(AccessibilityTextContentType)
    case speech(String, AnyHashable)
}

@frozen
public struct Text: Equatable, @unchecked Sendable {
    @usableFromInline
    @frozen package enum Storage: Equatable {
        case verbatim(String)
        case anyTextStorage(AnyTextStorage)

        @usableFromInline
        package static func == (lhs: Self, rhs: Self) -> Bool {
            switch (lhs, rhs) {
            case let (.verbatim(first), .verbatim(second)): return first == second
            case let (.anyTextStorage(first), .anyTextStorage(second)): return first.matches(second)
            default: return false
            }
        }
    }

    @usableFromInline
    @frozen package enum Modifier: Equatable {
        case color(Color?)
        case font(Font?)
        case italic
        case weight(Font.Weight?)
        case kerning(CGFloat)
        case tracking(CGFloat)
        case baseline(CGFloat)
        case rounded
        case anyTextModifier(AnyTextModifier)

        @usableFromInline
        package static func == (lhs: Self, rhs: Self) -> Bool {
            switch (lhs, rhs) {
            case let (.color(first), .color(second)): return first == second
            case let (.font(first), .font(second)): return first == second
            case (.italic, .italic), (.rounded, .rounded): return true
            case let (.weight(first), .weight(second)): return first == second
            case let (.kerning(first), .kerning(second)), let (.tracking(first), .tracking(second)),
                let (.baseline(first), .baseline(second)):
                return first == second
            case let (.anyTextModifier(first), .anyTextModifier(second)): return first.change == second.change
            default: return false
            }
        }
    }

    @usableFromInline package var storage: Storage
    @usableFromInline package var modifiers: [Modifier] = []

    @inlinable public init(verbatim content: String) { storage = .verbatim(content) }
    @_disfavoredOverload public init<Content: StringProtocol>(_ content: Content) {
        self.init(verbatim: String(content))
    }

    init(storage: AnyTextStorage) { self.storage = .anyTextStorage(storage) }

    public static func + (lhs: Text, rhs: Text) -> Text { Text(storage: JoinedText(lhs, rhs)) }

    func adding(_ modifier: Modifier) -> Text {
        var text = self
        text.modifiers.append(modifier)
        return text
    }
    func adding(_ change: TextRunChange) -> Text { adding(.anyTextModifier(AnyTextModifier(change))) }

    nonisolated public func font(_ font: Font?) -> Text { adding(.font(font)) }
    nonisolated public func fontDesign(_ design: Font.Design?) -> Text { adding(.design(design)) }
    nonisolated public func fontWidth(_ width: Font.Width?) -> Text { adding(.width(width)) }
    nonisolated public func fontWeight(_ weight: Font.Weight?) -> Text { adding(.weight(weight)) }
    nonisolated public func foregroundColor(_ color: Color?) -> Text { adding(.color(color)) }
    nonisolated public func bold() -> Text { bold(true) }
    nonisolated public func bold(_ isActive: Bool) -> Text { fontWeight(isActive ? .bold : .regular) }
    nonisolated public func italic() -> Text { adding(Modifier.italic) }
    nonisolated public func italic(_ isActive: Bool) -> Text { adding(.italic(isActive)) }
    nonisolated public func monospaced(_ isActive: Bool = true) -> Text {
        fontDesign(isActive ? .monospaced : nil)
    }
    nonisolated public func monospacedDigit() -> Text { adding(.digits) }
    nonisolated public func kerning(_ kerning: CGFloat) -> Text { adding(.kerning(kerning)) }
    nonisolated public func tracking(_ tracking: CGFloat) -> Text { adding(.tracking(tracking)) }
    nonisolated public func baselineOffset(_ baselineOffset: CGFloat) -> Text { adding(.baseline(baselineOffset)) }
    nonisolated public func underline(_ isActive: Bool = true, color: Color? = nil) -> Text {
        underline(isActive, pattern: .solid, color: color)
    }
    nonisolated public func underline(
        _ isActive: Bool = true, pattern: LineStyle.Pattern, color: Color? = nil
    ) -> Text {
        adding(.underline(isActive ? LineStyle(pattern: pattern, color: color) : nil))
    }
    nonisolated public func strikethrough(_ isActive: Bool = true, color: Color? = nil) -> Text {
        strikethrough(isActive, pattern: .solid, color: color)
    }
    nonisolated public func strikethrough(
        _ isActive: Bool = true, pattern: LineStyle.Pattern, color: Color? = nil
    ) -> Text {
        adding(.strike(isActive ? LineStyle(pattern: pattern, color: color) : nil))
    }
    nonisolated public func accessibilityLabel(_ label: Text) -> Text { adding(.accessibility(label)) }
    nonisolated public func accessibilityLabel(_ labelKey: LocalizedStringKey) -> Text {
        accessibilityLabel(Text(labelKey))
    }
    nonisolated public func accessibilityLabel<Label: StringProtocol>(_ label: Label) -> Text {
        accessibilityLabel(Text(label))
    }

    public enum Case: Hashable, Sendable { case uppercase, lowercase }
    public enum TruncationMode: Hashable, Sendable { case head, tail, middle }
    public struct LineStyle: Hashable, Sendable {
        public struct Pattern: Hashable, Sendable {
            let rawValue: Int
            public static let solid = Pattern(rawValue: 0)
            public static let dot = Pattern(rawValue: 0x100)
            public static let dash = Pattern(rawValue: 0x200)
            public static let dashDot = Pattern(rawValue: 0x300)
            public static let dashDotDot = Pattern(rawValue: 0x400)
        }
        let rawValue: Int
        let color: Color?

        public init(pattern: Pattern = .solid, color: Color? = nil) {
            rawValue = pattern.rawValue | 1
            self.color = color
        }
        public init?(nsUnderlineStyle: NSUnderlineStyle) {
            guard nsUnderlineStyle.rawValue & 0xff != 0 else { return nil }
            rawValue = nsUnderlineStyle.rawValue
            color = nil
        }
        public static let single = LineStyle()
    }

    var changesWithTime: Bool {
        if case let .anyTextStorage(box) = storage { return box.changesWithTime }
        return false
    }

    func runs(_ environment: EnvironmentValues, _ inherited: TextRunStyle, _ now: Date) -> NSAttributedString {
        var style = inherited
        for modifier in modifiers { style.apply(modifier, environment) }
        switch storage {
        case let .verbatim(string):
            return NSAttributedString(
                string: style.cased(string, environment), attributes: style.attributes(environment))
        case let .anyTextStorage(box): return box.runs(environment, style, now)
        }
    }
}

private final class JoinedText: AnyTextStorage {
    let first: Text
    let second: Text
    init(_ first: Text, _ second: Text) { (self.first, self.second) = (first, second) }

    override func matches(_ other: AnyTextStorage) -> Bool {
        guard let other = other as? JoinedText else { return false }
        return first == other.first && second == other.second
    }
    override var changesWithTime: Bool { first.changesWithTime || second.changesWithTime }
    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        let answer = NSMutableAttributedString(attributedString: first.runs(environment, style, now))
        answer.append(second.runs(environment, style, now))
        return answer
    }
}

struct TextRunStyle {
    var font: Font
    var settings: TextSettings
    var underline: Text.LineStyle?
    var strike: Text.LineStyle?
    var scale: CGFloat = 1
    var custom: [String: AnyHashable] = [:]
    var language: String?
    var foreground: AnyShapeStyle.Storage?

    init(_ environment: EnvironmentValues) {
        font = environment.font ?? .body
        settings = environment.textSettings
        underline = settings.underline
        strike = settings.strike
        language = environment.typesettingLanguage.identifier
        scale = environment[ViewTextScaleKey.self]
    }

    mutating func apply(_ modifier: Text.Modifier, _ environment: EnvironmentValues) {
        switch modifier {
        case let .color(color):
            settings.color = color ?? environment.textSettings.color
            foreground = nil
        case let .font(font): self.font = font ?? environment.font ?? .body
        case .italic: settings.italic = true
        case let .weight(weight): settings.weight = weight
        case let .kerning(amount): settings.kerning = amount
        case let .tracking(amount): settings.tracking = amount
        case let .baseline(amount): settings.baseline = amount
        case .rounded: settings.design = .rounded
        case let .anyTextModifier(box):
            switch box.change {
            case let .italic(active): settings.italic = active
            case let .design(design): settings.design = design
            case let .width(width): settings.width = width
            case .digits: settings.digits = true
            case let .underline(line): underline = line
            case let .strike(line): strike = line
            case let .scale(amount): scale = amount
            case let .custom(name, value): custom[name] = value
            case let .language(identifier): language = identifier
            case let .foreground(style): foreground = style
            case let .alternative(alternative): font = font._stylisticAlternative(alternative)
            case .accessibility, .heading, .accessibilityType, .speech: break
            }
        }
    }

    func cased(_ words: String, _ environment: EnvironmentValues) -> String {
        switch environment.textCase {
        case .uppercase?: return words.uppercased(with: environment.locale)
        case .lowercase?: return words.lowercased(with: environment.locale)
        case nil: return words
        }
    }

    func attributes(_ environment: EnvironmentValues) -> [NSAttributedString.Key: Any] {
        let font = font.changing { choice in
            choice.weight = settings.weight ?? choice.weight ?? (environment.legibilityWeight == .bold ? .bold : nil)
            choice.design = settings.design ?? choice.design
            choice.width = settings.width ?? choice.width
            choice.italic = choice.italic || settings.italic
            choice.digit = choice.digit || settings.digits
            choice.scale *= scale
        }.uiFont(at: environment.dynamicTypeSize)
        let foregroundStyle = foreground.map { storage -> ShapePaint in
            var shape = _ShapeStyle_Shape(environment: environment)
            storage.box.apply(&shape)
            return shape.paint
        } ?? ForegroundStyle().paint(in: environment)
        let color =
            (foreground == nil ? settings.color?.provider.uiColor(environment) : nil)
            ?? foregroundStyle.color.map { UIColor(cgColor: $0.cgColor) }
            ?? UIColor.label.resolvedColor(with: environment.traits)
        var attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        if let height = environment[ViewLineHeightKey.self] { attributes[textParagraphHeight] = height }
        if !environment[ViewWritingDirectionKey.self].usesContent {
            let paragraph = NSMutableParagraphStyle()
            paragraph.baseWritingDirection = environment.layoutDirection == .rightToLeft ? .rightToLeft : .leftToRight
            attributes[.paragraphStyle] = paragraph
        }
        let choice = self.font.provider.choice
        if choice.name == nil && choice.size == nil, let textStyle = choice.style {
            attributes[textParagraphAdvance] =
                textStyle.lineAdvance(at: environment.dynamicTypeSize) * choice.scale * scale
        }
        let offset: CGFloat
        switch choice.leading {
        case .standard: offset = 0
        case .tight: offset = -2
        case .loose: offset = 2
        }
        if offset != 0 { attributes[textParagraphLeading] = offset }
        if foregroundStyle.draw != nil && (foreground != nil || settings.color == nil) {
            attributes[textForegroundPaint] = foreground?.box ?? AnyShapeStyle(ForegroundStyle()).storage.box
        }
        for (name, value) in custom { attributes[NSAttributedString.Key(name)] = value.base }
        if let language { attributes[NSAttributedString.Key("CTLanguage")] = language }
        if let spacing = settings.tracking ?? settings.kerning { attributes[.kern] = spacing }
        if settings.baseline != 0 { attributes[.baselineOffset] = settings.baseline }
        if let underline {
            attributes[.underlineStyle] = underline.rawValue
            attributes[.underlineColor] = underline.color?.provider.uiColor(environment)
        }
        if let strike {
            attributes[.strikethroughStyle] = strike.rawValue
            attributes[.strikethroughColor] = strike.color?.provider.uiColor(environment)
        }
        return attributes
    }
}

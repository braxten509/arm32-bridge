// Font choices and their size at the user's current text setting.
//
// Used by Text and ScaledMetric.
// Uses UIKit to choose fonts and Core Text to read their names.
//
// Main parts, in order: stored choices, public font names, and font resolution.

import CoreGraphics
import CoreText
import Foundation
import UIKit

@usableFromInline
class AnyFontBox: @unchecked Sendable {
    let choice: FontChoice
    init(_ choice: FontChoice) { self.choice = choice }
}

struct FontChoice: Hashable {
    var name: String?
    var size: CGFloat?
    var style: Font.TextStyle?
    var weight: Font.Weight?
    var design: Font.Design = .default
    var width = Font.Width.standard
    var leading = Font.Leading.standard
    var italic = false
    var digit = false
    var lowerCaps = false
    var upperCaps = false
    var alternate: Font._StylisticAlternative?
    var scale: CGFloat = 1
}

@frozen
public struct Font: Hashable, Sendable {
    @usableFromInline internal var provider: AnyFontBox

    private init(_ choice: FontChoice) { provider = AnyFontBox(choice) }

    public static func == (lhs: Font, rhs: Font) -> Bool { lhs.provider.choice == rhs.provider.choice }
    public func hash(into hasher: inout Hasher) { hasher.combine(provider.choice) }

    @frozen public struct Weight: Hashable, Sendable {
        package var value: CGFloat
        public static let ultraLight = Weight(value: -0.8)
        public static let thin = Weight(value: -0.6)
        public static let light = Weight(value: -0.4)
        public static let regular = Weight(value: 0)
        public static let medium = Weight(value: 0.23)
        public static let semibold = Weight(value: 0.3)
        public static let bold = Weight(value: 0.4)
        public static let heavy = Weight(value: 0.56)
        public static let black = Weight(value: 0.62)
    }

    public struct Width: Hashable, Sendable {
        public var value: CGFloat
        public init(_ value: CGFloat) { self.value = value }
        public static let compressed = Width(-0.5)
        public static let condensed = Width(-0.25)
        public static let standard = Width(0)
        public static let expanded = Width(0.25)
    }

    public enum Design: Hashable, Sendable { case `default`, serif, rounded, monospaced }
    public enum Leading: Hashable, Sendable { case standard, tight, loose }
    public enum _Leading: Hashable { case tight, loose, standard }
    public enum _StylisticAlternative: Int, Hashable {
        case one = 1, two, three, four, five, six, seven, eight, nine, ten
        case eleven, twelve, thirteen, fourteen, fifteen, sixteen, seventeen, eighteen, nineteen, twenty
    }

    public enum TextStyle: CaseIterable, Hashable, Codable, Sendable {
        case largeTitle, title, title2, title3, headline, subheadline, body, callout
        case footnote, caption, caption2, extraLargeTitle, extraLargeTitle2

        var uiStyle: UIFont.TextStyle {
            switch self {
            case .largeTitle, .extraLargeTitle, .extraLargeTitle2: return .largeTitle
            case .title: return .title1
            case .title2: return .title2
            case .title3: return .title3
            case .headline: return .headline
            case .subheadline: return .subheadline
            case .body: return .body
            case .callout: return .callout
            case .footnote: return .footnote
            case .caption: return .caption1
            case .caption2: return .caption2
            }
        }

        var standardSize: CGFloat { size(at: .large) }

        func size(at size: DynamicTypeSize) -> CGFloat {
            let values: [CGFloat]
            switch self {
            case .largeTitle: values = [31, 32, 33, 34, 36, 38, 40, 44, 48, 52, 56, 60]
            case .title: values = [25, 26, 27, 28, 30, 32, 34, 38, 43, 48, 53, 58]
            case .title2: values = [19, 20, 21, 22, 24, 26, 28, 34, 39, 44, 50, 56]
            case .title3: values = [17, 18, 19, 20, 22, 24, 26, 31, 37, 43, 49, 55]
            case .headline: values = [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53]
            case .body: values = [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53]
            case .callout: values = [13, 14, 15, 16, 18, 20, 22, 26, 32, 38, 44, 51]
            case .subheadline: values = [12, 13, 14, 15, 17, 19, 21, 25, 30, 36, 42, 49]
            case .footnote: values = [12, 12, 12, 13, 15, 17, 19, 23, 27, 33, 38, 44]
            case .caption: values = [11, 11, 11, 12, 14, 16, 18, 22, 26, 32, 37, 43]
            case .caption2: values = [11, 11, 11, 11, 13, 15, 17, 20, 24, 29, 34, 40]
            case .extraLargeTitle: return 36 * Self.largeTitle.size(at: size) / 34
            case .extraLargeTitle2: return 28 * Self.largeTitle.size(at: size) / 34
            }
            return values[size.position]
        }

        func lineAdvance(at size: DynamicTypeSize) -> CGFloat {
            let values: [CGFloat]
            switch self {
            case .largeTitle: values = [38, 39, 40, 41, 43, 46, 48, 52, 57, 61, 66, 70]
            case .title: values = [31, 32, 33, 34, 36, 38, 41, 46, 51, 57, 61, 68]
            case .title2: values = [24, 25, 26, 28, 30, 32, 34, 41, 47, 52, 59, 66]
            case .title3: values = [22, 23, 24, 25, 28, 30, 32, 38, 44, 51, 58, 65]
            case .headline: values = [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 51, 62]
            case .body: values = [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 56, 62]
            case .callout: values = [18, 19, 20, 21, 23, 25, 28, 32, 39, 46, 52, 60]
            case .subheadline: values = [16, 18, 19, 20, 22, 24, 26, 31, 36, 43, 50, 58]
            case .footnote: values = [16, 16, 16, 18, 20, 22, 24, 29, 33, 40, 46, 52]
            case .caption: values = [13, 13, 13, 16, 19, 21, 23, 27, 32, 39, 44, 51]
            case .caption2: values = [13, 13, 13, 13, 18, 20, 22, 25, 29, 35, 41, 48]
            case .extraLargeTitle, .extraLargeTitle2: return (self.size(at: size) * 1.19336).rounded()
            }
            return values[size.position]
        }
    }

    public static let largeTitle = system(.largeTitle)
    public static let title = system(.title)
    public static let title2 = system(.title2)
    public static let title3 = system(.title3)
    public static let headline = system(.headline)
    public static let subheadline = system(.subheadline)
    public static let body = system(.body)
    public static let callout = system(.callout)
    public static let footnote = system(.footnote)
    public static let caption = system(.caption)
    public static let caption2 = system(.caption2)
    public static let extraLargeTitle = system(.extraLargeTitle)
    public static let extraLargeTitle2 = system(.extraLargeTitle2)
    public static var `default`: Font { .body }

    public static func system(size: CGFloat, weight: Weight? = nil, design: Design? = nil) -> Font {
        Font(FontChoice(size: size, weight: weight, design: design ?? .default))
    }

    @_disfavoredOverload
    public static func system(size: CGFloat, weight: Weight = .regular, design: Design = .default) -> Font {
        system(size: size, weight: Optional(weight), design: Optional(design))
    }

    public static func system(_ style: TextStyle, design: Design? = nil, weight: Weight? = nil) -> Font {
        Font(FontChoice(style: style, weight: weight, design: design ?? .default))
    }

    @_disfavoredOverload
    public static func system(_ style: TextStyle, design: Design = .default) -> Font {
        system(style, design: Optional(design))
    }

    public static func custom(_ name: String, size: CGFloat) -> Font { custom(name, size: size, relativeTo: .body) }
    public static func custom(_ name: String, size: CGFloat, relativeTo textStyle: TextStyle) -> Font {
        Font(FontChoice(name: name, size: size, style: textStyle))
    }
    public static func _custom(_ name: String, size: CGFloat, textStyle: TextStyle) -> Font {
        custom(name, size: size, relativeTo: textStyle)
    }
    public static func custom(_ name: String, fixedSize: CGFloat) -> Font {
        Font(FontChoice(name: name, size: fixedSize))
    }
    public static func _custom(_ name: String, verbatimSize: CGFloat) -> Font { custom(name, fixedSize: verbatimSize) }

    public init(_ font: CTFont) {
        self = .custom(CTFontCopyPostScriptName(font) as String, fixedSize: CTFontGetSize(font))
    }

    func changing(_ change: (inout FontChoice) -> Void) -> Font {
        var choice = provider.choice
        change(&choice)
        return Font(choice)
    }

    public func italic() -> Font { italic(true) }
    public func italic(_ isActive: Bool) -> Font { changing { $0.italic = isActive } }
    public func smallCaps() -> Font { smallCaps(true) }
    public func smallCaps(_ isActive: Bool) -> Font { lowercaseSmallCaps(isActive).uppercaseSmallCaps(isActive) }
    public func lowercaseSmallCaps() -> Font { lowercaseSmallCaps(true) }
    public func lowercaseSmallCaps(_ isActive: Bool) -> Font { changing { $0.lowerCaps = isActive } }
    public func uppercaseSmallCaps() -> Font { uppercaseSmallCaps(true) }
    public func uppercaseSmallCaps(_ isActive: Bool) -> Font { changing { $0.upperCaps = isActive } }
    public func monospacedDigit() -> Font { changing { $0.digit = true } }
    public func weight(_ weight: Weight) -> Font { changing { $0.weight = weight } }
    public func width(_ width: Width) -> Font { changing { $0.width = width } }
    public func bold() -> Font { bold(true) }
    public func bold(_ isActive: Bool) -> Font { changing { $0.weight = isActive ? .bold : .regular } }
    public func monospaced() -> Font { monospaced(true) }
    public func monospaced(_ isActive: Bool) -> Font { changing { $0.design = isActive ? .monospaced : .default } }
    public func leading(_ leading: Leading) -> Font { changing { $0.leading = leading } }
    public func _leading(_ leading: _Leading) -> Font {
        switch leading {
        case .tight: return self.leading(.tight)
        case .loose: return self.leading(.loose)
        case .standard: return self.leading(.standard)
        }
    }

    public func pointSize(_ size: CGFloat) -> Font {
        changing {
            $0.size = size; $0.style = nil
        }
    }
    public func scaled(by factor: CGFloat) -> Font { changing { $0.scale *= factor } }
    public func _stylisticAlternative(_ alternative: _StylisticAlternative) -> Font {
        changing { $0.alternate = alternative }
    }

    public struct Context: Hashable, Sendable, CustomDebugStringConvertible {
        let size: DynamicTypeSize
        public var debugDescription: String { "Font context (\(size))" }
    }

    public struct Resolved: Hashable, @unchecked Sendable {
        private let font: Font
        private let context: Context
        init(_ font: Font, _ context: Context) { self.font = font; self.context = context }

        public var ctFont: CTFont {
            let uiFont = font.uiFont(at: context.size)
            return CTFontCreateWithName(uiFont.fontName as CFString, uiFont.pointSize, nil)
        }
        public var isBold: Bool { weight.value >= Weight.bold.value }
        public var isItalic: Bool { font.provider.choice.italic }
        public var pointSize: CGFloat { font.uiFont(at: context.size).pointSize }
        public var weight: Weight { font.effectiveWeight }
        public var width: Width { font.provider.choice.width }
        public var leading: Leading { font.provider.choice.leading }
        public var isMonospaced: Bool { font.provider.choice.design == .monospaced }
        public var isLowercaseSmallCaps: Bool { font.provider.choice.lowerCaps }
        public var isUppercaseSmallCaps: Bool { font.provider.choice.upperCaps }
        public var isSmallCaps: Bool { isLowercaseSmallCaps && isUppercaseSmallCaps }
    }

    public func resolve(in context: Context) -> Resolved { Resolved(self, context) }

    private var effectiveWeight: Weight {
        let choice = provider.choice
        return choice.weight ?? (choice.style == .headline ? .semibold : .regular)
    }

    func uiFont(at typeSize: DynamicTypeSize) -> UIFont {
        let choice = provider.choice
        var size = choice.size ?? 17
        if let style = choice.style {
            let preferred = style.size(at: typeSize)
            size = choice.size.map { $0 * preferred / max(style.standardSize, 1) } ?? preferred
        }
        size *= choice.scale
        if !size.isFinite || size <= 0 { size = 1 }
        let weight = UIFont.Weight(rawValue: effectiveWeight.value)
        let base: UIFont
        if let name = choice.name, let custom = UIFont(name: name, size: size) {
            base = custom
        } else if choice.design == .monospaced {
            base = UIFont.monospacedSystemFont(ofSize: size, weight: weight)
        } else if choice.digit {
            base = UIFont.monospacedDigitSystemFont(ofSize: size, weight: weight)
        } else {
            base = UIFont.systemFont(ofSize: size, weight: weight)
        }
        var descriptor = base.fontDescriptor
        if descriptor.responds(to: NSSelectorFromString("fontDescriptorWithDesign:")) {
            if choice.design == .rounded { descriptor = descriptor.withDesign(.rounded) ?? descriptor }
            if choice.design == .serif { descriptor = descriptor.withDesign(.serif) ?? descriptor }
        }
        var traits = descriptor.symbolicTraits
        if choice.italic { traits.insert(.traitItalic) }
        if choice.width.value < 0 { traits.insert(.traitCondensed) }
        if choice.width.value > 0 { traits.insert(.traitExpanded) }
        if choice.name != nil, effectiveWeight.value >= Weight.bold.value { traits.insert(.traitBold) }
        if traits != descriptor.symbolicTraits { descriptor = descriptor.withSymbolicTraits(traits) ?? descriptor }
        var features: [[UIFontDescriptor.FeatureKey: Int]] = []
        if choice.lowerCaps { features.append([.type: 37, .selector: 1]) }
        if choice.upperCaps { features.append([.type: 38, .selector: 1]) }
        if let alternate = choice.alternate { features.append([.type: 35, .selector: alternate.rawValue * 2]) }
        if !features.isEmpty { descriptor = descriptor.addingAttributes([.featureSettings: features]) }
        return descriptor == base.fontDescriptor ? base : UIFont(descriptor: descriptor, size: size)
    }
}

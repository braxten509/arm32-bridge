// How the picture and the two texts of list contents look.
//
// Used by the list content configuration.
// Uses UIKit fonts, colors and the color transformers.
//
// Main parts, in order: picture properties, text properties, then their descriptions.

import Foundation

extension UIListContentConfiguration {
    public struct ImageProperties: Hashable {
        public var preferredSymbolConfiguration: UIImage.SymbolConfiguration?
        public var tintColor: UIColor?
        public var tintColorTransformer: UIConfigurationColorTransformer?
        public var cornerRadius: CGFloat = 0
        public var maximumSize: CGSize = .zero
        public var reservedLayoutSize: CGSize = .zero
        public var accessibilityIgnoresInvertColors: Bool = false
        public var strokeColor: UIColor?
        public var strokeColorTransformer: UIConfigurationColorTransformer?
        public var strokeWidth: CGFloat = 0

        public static let standardDimension: CGFloat = CGFloat.greatestFiniteMagnitude

        init() {}

        public func resolvedTintColor(for tintColor: UIColor) -> UIColor {
            let base = self.tintColor ?? tintColor
            return tintColorTransformer?(base) ?? base
        }

        public func resolvedStrokeColor(for tintColor: UIColor) -> UIColor {
            let base = strokeColor ?? tintColor
            return strokeColorTransformer?(base) ?? base
        }

        public static func == (a: Self, b: Self) -> Bool { a.compared == b.compared }

        public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

        private var compared: [AnyHashable] {
            [
                AnyHashable(preferredSymbolConfiguration), AnyHashable(tintColor),
                AnyHashable(tintColorTransformer?.identity), AnyHashable(cornerRadius),
                AnyHashable(configurationSize(maximumSize)), AnyHashable(configurationSize(reservedLayoutSize)),
                AnyHashable(accessibilityIgnoresInvertColors), AnyHashable(strokeColor),
                AnyHashable(strokeColorTransformer?.identity), AnyHashable(strokeWidth),
            ]
        }
    }

    public struct TextProperties: Hashable {
        public enum TextAlignment: Hashable {
            case natural
            case center
            case justified

            var native: NSTextAlignment {
                switch self {
                case .natural: return .natural
                case .center: return .center
                case .justified: return .justified
                }
            }
        }

        public enum TextTransform: Hashable {
            case none
            case uppercase
            case lowercase
            case capitalized

            func apply(_ text: String) -> String {
                switch self {
                case .none: return text
                case .uppercase: return text.localizedUppercase
                case .lowercase: return text.localizedLowercase
                case .capitalized: return text.localizedCapitalized
                }
            }
        }

        public var font: UIFont
        public var color: UIColor
        public var colorTransformer: UIConfigurationColorTransformer?
        public var alignment: TextAlignment = .natural
        public var lineBreakMode: NSLineBreakMode = .byWordWrapping
        public var numberOfLines: Int = 0
        public var adjustsFontSizeToFitWidth: Bool = false
        public var minimumScaleFactor: CGFloat = 0
        public var allowsDefaultTighteningForTruncation: Bool = false
        public var adjustsFontForContentSizeCategory: Bool = true
        public var showsExpansionTextWhenTruncated: Bool = false
        public var transform: TextTransform = .none

        init(_ style: UIFont.TextStyle, color: UIColor = .label) {
            font = UIFont.preferredFont(forTextStyle: style)
            self.color = color
        }

        public func resolvedColor() -> UIColor { colorTransformer?(color) ?? color }

        func content(_ plain: String?, _ styled: NSAttributedString?) -> ContentText {
            ContentText(
                plain: plain.map { transform.apply($0) }, styled: styled, font: font, color: resolvedColor(),
                alignment: alignment.native, numberOfLines: numberOfLines, lineBreakMode: lineBreakMode,
                adjustsFontSizeToFitWidth: adjustsFontSizeToFitWidth, minimumScaleFactor: minimumScaleFactor,
                adjustsFontForContentSizeCategory: adjustsFontForContentSizeCategory)
        }

        public static func == (a: Self, b: Self) -> Bool { a.compared == b.compared }

        public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

        private var compared: [AnyHashable] {
            [
                AnyHashable(font), AnyHashable(color), AnyHashable(colorTransformer?.identity),
                AnyHashable(alignment), AnyHashable(lineBreakMode.rawValue), AnyHashable(numberOfLines),
                AnyHashable(adjustsFontSizeToFitWidth), AnyHashable(minimumScaleFactor),
                AnyHashable(allowsDefaultTighteningForTruncation), AnyHashable(adjustsFontForContentSizeCategory),
                AnyHashable(showsExpansionTextWhenTruncated), AnyHashable(transform),
            ]
        }
    }
}

extension UIListContentConfiguration.ImageProperties: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "preferredSymbolConfiguration": preferredSymbolConfiguration as Any,
            "tintColor": tintColor as Any,
            "tintColorTransformer": tintColorTransformer as Any,
            "cornerRadius": cornerRadius,
            "maximumSize": maximumSize,
            "reservedLayoutSize": reservedLayoutSize,
            "accessibilityIgnoresInvertColors": accessibilityIgnoresInvertColors,
            "strokeColor": strokeColor as Any,
            "strokeColorTransformer": strokeColorTransformer as Any,
            "strokeWidth": strokeWidth,
        ], displayStyle: .struct)
    }
}

extension UIListContentConfiguration.TextProperties: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "font": font,
            "color": color,
            "colorTransformer": colorTransformer as Any,
            "alignment": alignment,
            "lineBreakMode": lineBreakMode,
            "numberOfLines": numberOfLines,
            "adjustsFontSizeToFitWidth": adjustsFontSizeToFitWidth,
            "minimumScaleFactor": minimumScaleFactor,
            "allowsDefaultTighteningForTruncation": allowsDefaultTighteningForTruncation,
            "adjustsFontForContentSizeCategory": adjustsFontForContentSizeCategory,
            "showsExpansionTextWhenTruncated": showsExpansionTextWhenTruncated,
            "transform": transform,
        ], displayStyle: .struct)
    }
}

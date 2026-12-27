// How the picture and the two texts of list contents look.
//
// Used by the list content configuration.
// Uses UIKit's own objects for both, through NativeConfiguration, and the color transformers.
//
// Main parts, in order: picture properties, text properties, then their descriptions.

import Foundation

extension UIListContentConfiguration {
    public struct ImageProperties: Hashable {
        var native: NativeConfiguration

        public static let standardDimension: CGFloat = CGFloat.greatestFiniteMagnitude

        init(native: NativeConfiguration) { self.native = native }

        public var preferredSymbolConfiguration: UIImage.SymbolConfiguration? {
            get { native.get("preferredSymbolConfiguration", or: nil as UIImage.SymbolConfiguration?) }
            set { native.set(newValue, for: "preferredSymbolConfiguration") }
        }

        public var tintColor: UIColor? {
            get { native.get("tintColor", or: nil as UIColor?) }
            set { native.set(newValue, for: "tintColor") }
        }

        public var tintColorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("tintColorTransformer") }
            set { native.setColorTransformer(newValue, for: "tintColorTransformer") }
        }

        public var cornerRadius: CGFloat {
            get { native.get("cornerRadius", or: CGFloat.zero) }
            set { native.set(newValue, for: "cornerRadius") }
        }

        public var maximumSize: CGSize {
            get { native.size("maximumSize") }
            set { native.setSize(newValue, for: "maximumSize") }
        }

        public var reservedLayoutSize: CGSize {
            get { native.size("reservedLayoutSize") }
            set { native.setSize(newValue, for: "reservedLayoutSize") }
        }

        public var accessibilityIgnoresInvertColors: Bool {
            get { native.get("accessibilityIgnoresInvertColors", or: false) }
            set { native.set(newValue, for: "accessibilityIgnoresInvertColors") }
        }

        public var strokeColor: UIColor? {
            get { native.get("strokeColor", or: nil as UIColor?) }
            set { native.set(newValue, for: "strokeColor") }
        }

        public var strokeColorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("strokeColorTransformer") }
            set { native.setColorTransformer(newValue, for: "strokeColorTransformer") }
        }

        public var strokeWidth: CGFloat {
            get { native.get("strokeWidth", or: CGFloat.zero) }
            set { native.set(newValue, for: "strokeWidth") }
        }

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

            /// In the order of UIKit's own numbers.
            static let ordered: [TextAlignment] = [.natural, .center, .justified]
        }

        public enum TextTransform: Hashable {
            case none
            case uppercase
            case lowercase
            case capitalized

            /// In the order of UIKit's own numbers.
            static let ordered: [TextTransform] = [.none, .uppercase, .lowercase, .capitalized]
        }

        var native: NativeConfiguration

        init(native: NativeConfiguration) { self.native = native }

        public var font: UIFont {
            get { native.get("font", or: UIFont.preferredFont(forTextStyle: .body)) }
            set { native.set(newValue, for: "font") }
        }

        public var color: UIColor {
            get { native.get("color", or: UIColor.label) }
            set { native.set(newValue, for: "color") }
        }

        public var colorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("colorTransformer") }
            set { native.setColorTransformer(newValue, for: "colorTransformer") }
        }

        public var alignment: TextAlignment {
            get { valueAt(native.get("alignment", or: 0), in: TextAlignment.ordered) ?? .natural }
            set { native.set(TextAlignment.ordered.firstIndex(of: newValue), for: "alignment") }
        }

        public var lineBreakMode: NSLineBreakMode {
            get { NSLineBreakMode(rawValue: native.get("lineBreakMode", or: 0)) ?? .byWordWrapping }
            set { native.set(newValue.rawValue, for: "lineBreakMode") }
        }

        public var numberOfLines: Int {
            get { native.get("numberOfLines", or: 0) }
            set { native.set(newValue, for: "numberOfLines") }
        }

        public var adjustsFontSizeToFitWidth: Bool {
            get { native.get("adjustsFontSizeToFitWidth", or: false) }
            set { native.set(newValue, for: "adjustsFontSizeToFitWidth") }
        }

        public var minimumScaleFactor: CGFloat {
            get { native.get("minimumScaleFactor", or: CGFloat.zero) }
            set { native.set(newValue, for: "minimumScaleFactor") }
        }

        public var allowsDefaultTighteningForTruncation: Bool {
            get { native.get("allowsDefaultTighteningForTruncation", or: false) }
            set { native.set(newValue, for: "allowsDefaultTighteningForTruncation") }
        }

        public var adjustsFontForContentSizeCategory: Bool {
            get { native.get("adjustsFontForContentSizeCategory", or: true) }
            set { native.set(newValue, for: "adjustsFontForContentSizeCategory") }
        }

        public var showsExpansionTextWhenTruncated: Bool {
            get { native.get("showsExpansionTextWhenTruncated", or: false) }
            set { native.set(newValue, for: "showsExpansionTextWhenTruncated") }
        }

        public var transform: TextTransform {
            get { valueAt(native.get("transform", or: 0), in: TextTransform.ordered) ?? TextTransform.none }
            set { native.set(TextTransform.ordered.firstIndex(of: newValue), for: "transform") }
        }

        public func resolvedColor() -> UIColor { colorTransformer?(color) ?? color }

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

private func valueAt<Value>(_ place: Int, in list: [Value]) -> Value? {
    list.indices.contains(place) ? list[place] : nil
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

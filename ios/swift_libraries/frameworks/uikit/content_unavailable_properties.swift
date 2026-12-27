// How the picture, texts and buttons of an unavailable-content message look.
//
// Used by the unavailable content configuration.
// Uses UIKit fonts, colors, actions and menus.
//
// Main parts, in order: picture, text and button properties, alignment, then descriptions.

import Foundation

extension UIContentUnavailableConfiguration {
    public struct ImageProperties: Hashable {
        public var preferredSymbolConfiguration: UIImage.SymbolConfiguration?
        public var tintColor: UIColor?
        public var cornerRadius: CGFloat = 0
        public var maximumSize: CGSize = .zero
        public var accessibilityIgnoresInvertColors: Bool = false

        init() {}

        public static func == (a: Self, b: Self) -> Bool { a.compared == b.compared }

        public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

        private var compared: [AnyHashable] {
            [
                AnyHashable(preferredSymbolConfiguration), AnyHashable(tintColor), AnyHashable(cornerRadius),
                AnyHashable(configurationSize(maximumSize)), AnyHashable(accessibilityIgnoresInvertColors),
            ]
        }
    }

    public struct TextProperties: Hashable {
        public var font: UIFont
        public var color: UIColor
        public var lineBreakMode: NSLineBreakMode = .byWordWrapping
        public var numberOfLines: Int = 0
        public var adjustsFontSizeToFitWidth: Bool = false
        public var minimumScaleFactor: CGFloat = 0
        public var allowsDefaultTighteningForTruncation: Bool = false

        init(_ style: UIFont.TextStyle, color: UIColor) {
            font = UIFont.preferredFont(forTextStyle: style)
            self.color = color
        }

        func content(_ plain: String?, _ styled: NSAttributedString?) -> ContentText {
            ContentText(
                plain: plain, styled: styled, font: font, color: color, alignment: .center,
                numberOfLines: numberOfLines, lineBreakMode: lineBreakMode,
                adjustsFontSizeToFitWidth: adjustsFontSizeToFitWidth, minimumScaleFactor: minimumScaleFactor)
        }

        public static func == (a: Self, b: Self) -> Bool { a.compared == b.compared }

        public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

        private var compared: [AnyHashable] {
            [
                AnyHashable(font), AnyHashable(color), AnyHashable(lineBreakMode.rawValue),
                AnyHashable(numberOfLines), AnyHashable(adjustsFontSizeToFitWidth), AnyHashable(minimumScaleFactor),
                AnyHashable(allowsDefaultTighteningForTruncation),
            ]
        }
    }

    public struct ButtonProperties: Hashable {
        public var primaryAction: UIAction?
        public var menu: UIMenu?
        public var isEnabled: Bool = true
        public var role: UIButton.Role = .normal

        init() {}

        public static func == (a: Self, b: Self) -> Bool { a.compared == b.compared }

        public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

        private var compared: [AnyHashable] {
            [
                AnyHashable(primaryAction), AnyHashable(menu), AnyHashable(isEnabled), AnyHashable(role.rawValue),
            ]
        }
    }

    public enum Alignment: Hashable {
        case natural
        case center
    }
}

extension UIContentUnavailableConfiguration.ImageProperties: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "preferredSymbolConfiguration": preferredSymbolConfiguration as Any,
            "tintColor": tintColor as Any,
            "cornerRadius": cornerRadius,
            "maximumSize": maximumSize,
            "accessibilityIgnoresInvertColors": accessibilityIgnoresInvertColors,
        ], displayStyle: .struct)
    }
}

extension UIContentUnavailableConfiguration.TextProperties: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "font": font,
            "color": color,
            "lineBreakMode": lineBreakMode,
            "numberOfLines": numberOfLines,
            "adjustsFontSizeToFitWidth": adjustsFontSizeToFitWidth,
            "minimumScaleFactor": minimumScaleFactor,
            "allowsDefaultTighteningForTruncation": allowsDefaultTighteningForTruncation,
        ], displayStyle: .struct)
    }
}

extension UIContentUnavailableConfiguration.ButtonProperties: CustomStringConvertible, CustomDebugStringConvertible,
    CustomReflectable
{
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "primaryAction": primaryAction as Any,
            "menu": menu as Any,
            "isEnabled": isEnabled,
            "role": role,
        ], displayStyle: .struct)
    }
}

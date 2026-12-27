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
        public var cornerRadius: CGFloat
        public var maximumSize: CGSize
        public var accessibilityIgnoresInvertColors: Bool

        init(_ native: NativeConfiguration) {
            preferredSymbolConfiguration = native.get("preferredSymbolConfiguration", or: nil)
            tintColor = native.get("tintColor", or: nil)
            cornerRadius = native.get("cornerRadius", or: 0)
            maximumSize = native.size("maximumSize")
            accessibilityIgnoresInvertColors = native.get("accessibilityIgnoresInvertColors", or: false)
        }

        func give(to native: inout NativeConfiguration) {
            native.set(preferredSymbolConfiguration, for: "preferredSymbolConfiguration")
            native.set(tintColor, for: "tintColor")
            native.set(cornerRadius, for: "cornerRadius")
            native.setSize(maximumSize, for: "maximumSize")
            native.set(accessibilityIgnoresInvertColors, for: "accessibilityIgnoresInvertColors")
        }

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
        public var lineBreakMode: NSLineBreakMode
        public var numberOfLines: Int
        public var adjustsFontSizeToFitWidth: Bool
        public var minimumScaleFactor: CGFloat
        public var allowsDefaultTighteningForTruncation: Bool

        init(_ native: NativeConfiguration) {
            font = native.get("font", or: UIFont.preferredFont(forTextStyle: .body))
            color = native.get("color", or: .label)
            lineBreakMode = NSLineBreakMode(rawValue: native.get("lineBreakMode", or: 0)) ?? .byWordWrapping
            numberOfLines = native.get("numberOfLines", or: 0)
            adjustsFontSizeToFitWidth = native.get("adjustsFontSizeToFitWidth", or: false)
            minimumScaleFactor = native.get("minimumScaleFactor", or: 0)
            allowsDefaultTighteningForTruncation = native.get("allowsDefaultTighteningForTruncation", or: false)
        }

        func give(to native: inout NativeConfiguration) {
            native.set(font, for: "font")
            native.set(color, for: "color")
            native.set(lineBreakMode.rawValue, for: "lineBreakMode")
            native.set(numberOfLines, for: "numberOfLines")
            native.set(adjustsFontSizeToFitWidth, for: "adjustsFontSizeToFitWidth")
            native.set(minimumScaleFactor, for: "minimumScaleFactor")
            native.set(allowsDefaultTighteningForTruncation, for: "allowsDefaultTighteningForTruncation")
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

        func give(to native: inout NativeConfiguration) {
            native.set(primaryAction, for: "primaryAction")
            native.set(menu, for: "menu")
            native.set(isEnabled, for: "enabled")
            native.set(role.rawValue, for: "role")
        }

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

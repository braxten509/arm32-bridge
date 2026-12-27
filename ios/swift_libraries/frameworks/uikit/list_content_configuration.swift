// The usual contents of a list row or header: a picture, a text and a second text.
//
// Used by cells, list headers and the list content view.
// Uses UIKit's Objective-C list configuration, which holds every value, through NativeConfiguration.
//
// Main parts, in order: the values, ready-made styles, state updates, the native object, then equality.

import Foundation
import ObjectiveC

public struct UIListContentConfiguration: UIContentConfiguration, Hashable {
    private var native: NativeConfiguration
    public var imageProperties: ImageProperties
    public var textProperties: TextProperties
    public var secondaryTextProperties: TextProperties

    /// The ready-made one that UIKit's class method of this name gives.
    fileprivate init(_ maker: String) { self.init(object: makeUIKitObject("UIListContentConfiguration", factory: maker)) }

    /// The values of one of UIKit's own objects.
    init(object: NSObject) {
        native = NativeConfiguration(object, copy: true)
        imageProperties = ImageProperties(native: Self.part("imageProperties", of: object))
        textProperties = TextProperties(native: Self.part("textProperties", of: object))
        secondaryTextProperties = TextProperties(native: Self.part("secondaryTextProperties", of: object))
    }

    private static func part(_ key: String, of object: NSObject) -> NativeConfiguration {
        NativeConfiguration(object.value(forKey: key) as! NSObject, copy: true)
    }

    public var image: UIImage? {
        get { native.get("image", or: nil as UIImage?) }
        set { native.set(newValue, for: "image") }
    }

    public var text: String? {
        get { native.get("text", or: nil as String?) }
        set { native.set(newValue, for: "text", insteadOf: "attributedText") }
    }

    public var attributedText: NSAttributedString? {
        get { native.get("attributedText", or: nil as NSAttributedString?) }
        set { native.set(newValue, for: "attributedText", insteadOf: "text") }
    }

    public var secondaryText: String? {
        get { native.get("secondaryText", or: nil as String?) }
        set { native.set(newValue, for: "secondaryText", insteadOf: "secondaryAttributedText") }
    }

    public var secondaryAttributedText: NSAttributedString? {
        get { native.get("secondaryAttributedText", or: nil as NSAttributedString?) }
        set { native.set(newValue, for: "secondaryAttributedText", insteadOf: "secondaryText") }
    }

    public var axesPreservingSuperviewLayoutMargins: UIAxis {
        get { UIAxis(rawValue: native.get("axesPreservingSuperviewLayoutMargins", or: UIAxis.both.rawValue)) }
        set { native.set(newValue.rawValue, for: "axesPreservingSuperviewLayoutMargins") }
    }

    public var directionalLayoutMargins: NSDirectionalEdgeInsets {
        get { native.insets("directionalLayoutMargins") }
        set { native.setInsets(newValue, for: "directionalLayoutMargins") }
    }

    public var prefersSideBySideTextAndSecondaryText: Bool {
        get { native.get("prefersSideBySideTextAndSecondaryText", or: false) }
        set { native.set(newValue, for: "prefersSideBySideTextAndSecondaryText") }
    }

    public var imageToTextPadding: CGFloat {
        get { native.get("imageToTextPadding", or: CGFloat.zero) }
        set { native.set(newValue, for: "imageToTextPadding") }
    }

    public var textToSecondaryTextHorizontalPadding: CGFloat {
        get { native.get("textToSecondaryTextHorizontalPadding", or: CGFloat.zero) }
        set { native.set(newValue, for: "textToSecondaryTextHorizontalPadding") }
    }

    public var textToSecondaryTextVerticalPadding: CGFloat {
        get { native.get("textToSecondaryTextVerticalPadding", or: CGFloat.zero) }
        set { native.set(newValue, for: "textToSecondaryTextVerticalPadding") }
    }

    public var alpha: CGFloat {
        get { native.get("alpha", or: CGFloat(1)) }
        set { native.set(newValue, for: "alpha") }
    }

    public static func cell() -> UIListContentConfiguration { Self("cellConfiguration") }

    public static func subtitleCell() -> UIListContentConfiguration { Self("subtitleCellConfiguration") }

    public static func valueCell() -> UIListContentConfiguration { Self("valueCellConfiguration") }

    public static func header() -> UIListContentConfiguration { Self("headerConfiguration") }

    public static func footer() -> UIListContentConfiguration { Self("footerConfiguration") }

    public static func prominentInsetGroupedHeader() -> UIListContentConfiguration {
        Self("prominentInsetGroupedHeaderConfiguration")
    }

    public static func extraProminentInsetGroupedHeader() -> UIListContentConfiguration {
        Self("extraProminentInsetGroupedHeaderConfiguration")
    }

    public static func accompaniedSidebarCell() -> UIListContentConfiguration {
        Self("accompaniedSidebarCellConfiguration")
    }

    public static func accompaniedSidebarSubtitleCell() -> UIListContentConfiguration {
        Self("accompaniedSidebarSubtitleCellConfiguration")
    }

    @MainActor public func makeContentView() -> any UIView & UIContentView {
        UIListContentView(configuration: self)
    }

    /// The same settings for another state; what the game set itself stays.
    public func updated(for state: any UIConfigurationState) -> UIListContentConfiguration {
        let updated = NativeConfiguration(nativeObject())
            .updated("updatedConfigurationForState:", with: nativeConfigurationState(state)).object
        var result = self
        result.native = native.showing(updated)
        result.imageProperties.native = imageProperties.native.showing(Self.part("imageProperties", of: updated).object)
        result.textProperties.native = textProperties.native.showing(Self.part("textProperties", of: updated).object)
        result.secondaryTextProperties.native = secondaryTextProperties.native.showing(
            Self.part("secondaryTextProperties", of: updated).object)
        return result
    }

    /// UIKit's Objective-C configuration with the same contents.
    func nativeObject() -> NSObject {
        let object = native.object.copy() as! NSObject
        let selector = NSSelectorFromString("gamebridgeTakePart:named:")
        for (name, part) in [
            ("imageProperties", imageProperties.native), ("textProperties", textProperties.native),
            ("secondaryTextProperties", secondaryTextProperties.native),
        ] {
            _ = object.perform(selector, with: part.object, with: name)
        }
        return object
    }

    public static func == (a: UIListContentConfiguration, b: UIListContentConfiguration) -> Bool {
        a.compared == b.compared
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

    private var compared: [AnyHashable] {
        [
            AnyHashable(image), AnyHashable(imageProperties), AnyHashable(text), AnyHashable(attributedText),
            AnyHashable(textProperties), AnyHashable(secondaryText), AnyHashable(secondaryAttributedText),
            AnyHashable(secondaryTextProperties), AnyHashable(axesPreservingSuperviewLayoutMargins.rawValue),
            AnyHashable(configurationInsets(directionalLayoutMargins)),
            AnyHashable(prefersSideBySideTextAndSecondaryText), AnyHashable(imageToTextPadding),
            AnyHashable(textToSecondaryTextHorizontalPadding), AnyHashable(textToSecondaryTextVerticalPadding),
            AnyHashable(alpha),
        ]
    }
}

func setIfTaken(_ object: NSObject, _ key: String, _ value: Any?) {
    let setter = "set" + key.prefix(1).uppercased() + key.dropFirst() + ":"
    if object.responds(to: NSSelectorFromString(setter)) { object.setValue(value, forKey: key) }
}

extension UIListContentConfiguration {
    public static func plainHeader() -> UIListContentConfiguration { Self("plainHeaderConfiguration") }

    public static func plainFooter() -> UIListContentConfiguration { Self("plainFooterConfiguration") }

    public static func groupedHeader() -> UIListContentConfiguration { Self("groupedHeaderConfiguration") }

    public static func groupedFooter() -> UIListContentConfiguration { Self("groupedFooterConfiguration") }

    public static func sidebarCell() -> UIListContentConfiguration { Self("sidebarCellConfiguration") }

    public static func sidebarSubtitleCell() -> UIListContentConfiguration { Self("sidebarSubtitleCellConfiguration") }

    public static func sidebarHeader() -> UIListContentConfiguration { Self("sidebarHeaderConfiguration") }
}

extension UIListContentConfiguration: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "image": image as Any,
            "imageProperties": imageProperties,
            "text": text as Any,
            "attributedText": attributedText as Any,
            "textProperties": textProperties,
            "secondaryText": secondaryText as Any,
            "secondaryAttributedText": secondaryAttributedText as Any,
            "secondaryTextProperties": secondaryTextProperties,
            "directionalLayoutMargins": directionalLayoutMargins,
            "prefersSideBySideTextAndSecondaryText": prefersSideBySideTextAndSecondaryText,
            "imageToTextPadding": imageToTextPadding,
            "textToSecondaryTextHorizontalPadding": textToSecondaryTextHorizontalPadding,
            "textToSecondaryTextVerticalPadding": textToSecondaryTextVerticalPadding,
            "alpha": alpha,
        ], displayStyle: .struct)
    }
}

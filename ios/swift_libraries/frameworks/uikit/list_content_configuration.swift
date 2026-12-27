// The usual contents of a list row or header: a picture, a text and a second text.
//
// Used by cells, list headers and the list content view.
// Uses the shared content drawing and UIKit's Objective-C list configuration for table cells.
//
// Main parts, in order: the values, ready-made styles, state updates, drawing, then equality.

import Foundation
import ObjectiveC

public struct UIListContentConfiguration: UIContentConfiguration, Hashable {
    public var image: UIImage?
    public var imageProperties = ImageProperties()
    public var text: String? {
        didSet { if text != nil { attributedText = nil } }
    }
    public var attributedText: NSAttributedString? {
        didSet { if attributedText != nil { text = nil } }
    }
    public var textProperties: TextProperties
    public var secondaryText: String? {
        didSet { if secondaryText != nil { secondaryAttributedText = nil } }
    }
    public var secondaryAttributedText: NSAttributedString? {
        didSet { if secondaryAttributedText != nil { secondaryText = nil } }
    }
    public var secondaryTextProperties: TextProperties
    public var axesPreservingSuperviewLayoutMargins: UIAxis = .both
    public var directionalLayoutMargins = NSDirectionalEdgeInsets(top: 11, leading: 16, bottom: 11, trailing: 16)
    public var prefersSideBySideTextAndSecondaryText: Bool = false
    public var imageToTextPadding: CGFloat = 16
    public var textToSecondaryTextHorizontalPadding: CGFloat = 16
    public var textToSecondaryTextVerticalPadding: CGFloat = 2
    public var alpha: CGFloat = 1

    private init(
        _ style: UIFont.TextStyle, color: UIColor = .label, secondary: UIFont.TextStyle = .caption1,
        secondaryColor: UIColor = .label
    ) {
        textProperties = TextProperties(style, color: color)
        secondaryTextProperties = TextProperties(secondary, color: secondaryColor)
    }

    public static func cell() -> UIListContentConfiguration { UIListContentConfiguration(.body) }

    public static func subtitleCell() -> UIListContentConfiguration { UIListContentConfiguration(.body) }

    public static func valueCell() -> UIListContentConfiguration {
        var made = UIListContentConfiguration(.body, secondary: .body, secondaryColor: .secondaryLabel)
        made.prefersSideBySideTextAndSecondaryText = true
        return made
    }

    public static func header() -> UIListContentConfiguration { UIListContentConfiguration(.headline) }

    public static func footer() -> UIListContentConfiguration {
        UIListContentConfiguration(.footnote, color: .secondaryLabel, secondaryColor: .secondaryLabel)
    }

    public static func prominentInsetGroupedHeader() -> UIListContentConfiguration { boldHeader(.title3) }

    public static func extraProminentInsetGroupedHeader() -> UIListContentConfiguration { boldHeader(.title2) }

    private static func boldHeader(_ style: UIFont.TextStyle) -> UIListContentConfiguration {
        var made = UIListContentConfiguration(style, secondary: .body)
        let descriptor = made.textProperties.font.fontDescriptor
        if let bold = descriptor.withSymbolicTraits(.traitBold) {
            made.textProperties.font = UIFont(descriptor: bold, size: 0)
        }
        return made
    }

    public static func accompaniedSidebarCell() -> UIListContentConfiguration { cell() }

    public static func accompaniedSidebarSubtitleCell() -> UIListContentConfiguration { subtitleCell() }

    @MainActor public func makeContentView() -> any UIView & UIContentView {
        UIListContentView(configuration: self)
    }

    public func updated(for state: any UIConfigurationState) -> UIListContentConfiguration {
        var result = self
        guard let cell = state as? UICellConfigurationState, cell.isDisabled else { return result }
        result.textProperties.color = .tertiaryLabel
        result.secondaryTextProperties.color = .tertiaryLabel
        result.imageProperties.tintColor = .tertiaryLabel
        return result
    }

    var layout: ContentLayout {
        let picture = ContentPicture(
            image: image, tintColor: imageProperties.tintColor.map { imageProperties.resolvedTintColor(for: $0) },
            cornerRadius: imageProperties.cornerRadius, maximumSize: imageProperties.maximumSize,
            reservedSize: imageProperties.reservedLayoutSize,
            strokeColor: imageProperties.strokeColor.map { imageProperties.resolvedStrokeColor(for: $0) },
            strokeWidth: imageProperties.strokeWidth,
            ignoresInvertColors: imageProperties.accessibilityIgnoresInvertColors,
            symbolConfiguration: imageProperties.preferredSymbolConfiguration)
        let side = prefersSideBySideTextAndSecondaryText
        return ContentLayout(
            picture: picture,
            texts: [
                textProperties.content(text, attributedText),
                secondaryTextProperties.content(secondaryText, secondaryAttributedText),
            ],
            margins: directionalLayoutMargins, vertical: false, sideBySide: side, pictureSpacing: imageToTextPadding,
            textSpacing: side ? textToSecondaryTextHorizontalPadding : textToSecondaryTextVerticalPadding,
            alignment: .center)
    }

    /// UIKit's Objective-C configuration with the same contents.
    func nativeObject() -> NSObject {
        let object = makeUIKitObject("UIListContentConfiguration")
        setIfTaken(object, "image", image)
        setIfTaken(object, "text", text.map { textProperties.transform.apply($0) })
        setIfTaken(object, "attributedText", attributedText)
        setIfTaken(object, "secondaryText", secondaryText.map { secondaryTextProperties.transform.apply($0) })
        setIfTaken(object, "secondaryAttributedText", secondaryAttributedText)
        for (key, properties) in [
            ("textProperties", textProperties), ("secondaryTextProperties", secondaryTextProperties),
        ] {
            guard object.responds(to: NSSelectorFromString(key)),
                let part = object.value(forKey: key) as? NSObject
            else { continue }
            setIfTaken(part, "font", properties.font)
            setIfTaken(part, "color", properties.resolvedColor())
            setIfTaken(part, "numberOfLines", properties.numberOfLines)
            setIfTaken(part, "alignment", properties.alignment.native.rawValue)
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
    public static func plainHeader() -> UIListContentConfiguration { header() }

    public static func plainFooter() -> UIListContentConfiguration { footer() }

    public static func groupedHeader() -> UIListContentConfiguration {
        var made = UIListContentConfiguration(.footnote, color: .secondaryLabel, secondaryColor: .secondaryLabel)
        made.textProperties.transform = .uppercase
        return made
    }

    public static func groupedFooter() -> UIListContentConfiguration { footer() }

    public static func sidebarCell() -> UIListContentConfiguration { cell() }

    public static func sidebarSubtitleCell() -> UIListContentConfiguration { subtitleCell() }

    public static func sidebarHeader() -> UIListContentConfiguration { header() }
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

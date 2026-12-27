// The message a screen shows while it has nothing else: empty, loading or nothing found.
//
// Used by view controllers and the unavailable content view.
// Uses the shared content drawing, button configurations and Foundation's localized texts.
//
// Main parts, in order: the values, ready-made messages, state updates, drawing, then equality.

import Foundation

public struct UIContentUnavailableConfiguration: UIContentConfiguration, Hashable {
    public var image: UIImage?
    public var imageProperties = ImageProperties()
    public var text: String? {
        didSet { if text != nil { attributedText = nil } }
    }
    public var attributedText: NSAttributedString? {
        didSet { if attributedText != nil { text = nil } }
    }
    public var textProperties = TextProperties(.title2, color: .label)
    public var secondaryText: String? {
        didSet { if secondaryText != nil { secondaryAttributedText = nil } }
    }
    public var secondaryAttributedText: NSAttributedString? {
        didSet { if secondaryAttributedText != nil { secondaryText = nil } }
    }
    public var secondaryTextProperties = TextProperties(.subheadline, color: .secondaryLabel)
    public var button: UIButton.Configuration = .plain()
    public var buttonProperties = ButtonProperties()
    public var secondaryButton: UIButton.Configuration = .plain()
    public var secondaryButtonProperties = ButtonProperties()
    public var alignment: Alignment = .center
    public var axesPreservingSuperviewLayoutMargins: UIAxis = .horizontal
    public var directionalLayoutMargins = NSDirectionalEdgeInsets(top: 16, leading: 16, bottom: 16, trailing: 16)
    public var imageToTextPadding: CGFloat = 12
    public var textToSecondaryTextPadding: CGFloat = 4
    public var textToButtonPadding: CGFloat = 20
    public var buttonToSecondaryButtonPadding: CGFloat = 8
    public var background: UIBackgroundConfiguration = .clear()
    private var isSearch = false

    private init() {}

    public static func empty() -> UIContentUnavailableConfiguration { UIContentUnavailableConfiguration() }

    public static func loading() -> UIContentUnavailableConfiguration {
        var made = UIContentUnavailableConfiguration()
        made.text = "Loading..."
        made.textProperties = TextProperties(.subheadline, color: .secondaryLabel)
        return made
    }

    public static func search() -> UIContentUnavailableConfiguration {
        var made = UIContentUnavailableConfiguration()
        made.isSearch = true
        made.image = UIImage(systemName: "magnifyingglass")
        made.imageProperties.tintColor = .secondaryLabel
        made.text = "No Results"
        made.secondaryText = "Check the spelling or try a new search."
        return made
    }

    @MainActor public func makeContentView() -> any UIView & UIContentView {
        UIContentUnavailableView(configuration: self)
    }

    public func updated(for state: any UIConfigurationState) -> UIContentUnavailableConfiguration {
        var result = self
        if isSearch, let unavailable = state as? UIContentUnavailableConfigurationState,
            let query = unavailable.searchText, !query.isEmpty
        {
            result.text = "No Results for \u{201C}\(query)\u{201D}"
        }
        return result
    }

    var layout: ContentLayout {
        let picture = ContentPicture(
            image: image, tintColor: imageProperties.tintColor, cornerRadius: imageProperties.cornerRadius,
            maximumSize: imageProperties.maximumSize,
            ignoresInvertColors: imageProperties.accessibilityIgnoresInvertColors,
            symbolConfiguration: imageProperties.preferredSymbolConfiguration)
        var buttons: [ContentButton] = []
        for (configuration, properties) in [(button, buttonProperties), (secondaryButton, secondaryButtonProperties)]
        where configuration.title != nil || configuration.attributedTitle != nil || configuration.image != nil {
            buttons.append(
                ContentButton(
                    configuration: configuration, action: properties.primaryAction, menu: properties.menu,
                    isEnabled: properties.isEnabled, role: properties.role))
        }
        return ContentLayout(
            picture: picture,
            texts: [
                textProperties.content(text, attributedText),
                secondaryTextProperties.content(secondaryText, secondaryAttributedText),
            ],
            buttons: buttons, margins: directionalLayoutMargins, vertical: true, pictureSpacing: imageToTextPadding,
            textSpacing: textToSecondaryTextPadding, buttonSpacing: textToButtonPadding,
            buttonsGap: buttonToSecondaryButtonPadding, alignment: alignment == .center ? .center : .leading)
    }

    func nativeObject() -> NSObject {
        let object = makeUIKitObject("UIContentUnavailableConfiguration")
        setIfTaken(object, "image", image)
        setIfTaken(object, "text", text)
        setIfTaken(object, "attributedText", attributedText)
        setIfTaken(object, "secondaryText", secondaryText)
        setIfTaken(object, "secondaryAttributedText", secondaryAttributedText)
        return object
    }

    public static func == (a: UIContentUnavailableConfiguration, b: UIContentUnavailableConfiguration) -> Bool {
        a.compared == b.compared
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

    private var compared: [AnyHashable] {
        [
            AnyHashable(image), AnyHashable(imageProperties), AnyHashable(text), AnyHashable(attributedText),
            AnyHashable(textProperties), AnyHashable(secondaryText), AnyHashable(secondaryAttributedText),
            AnyHashable(secondaryTextProperties), AnyHashable(button), AnyHashable(buttonProperties),
            AnyHashable(secondaryButton), AnyHashable(secondaryButtonProperties), AnyHashable(alignment),
            AnyHashable(axesPreservingSuperviewLayoutMargins.rawValue),
            AnyHashable(configurationInsets(directionalLayoutMargins)), AnyHashable(imageToTextPadding),
            AnyHashable(textToSecondaryTextPadding), AnyHashable(textToButtonPadding),
            AnyHashable(buttonToSecondaryButtonPadding), AnyHashable(background),
        ]
    }
}

extension UIContentUnavailableConfiguration: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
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
            "button": button,
            "buttonProperties": buttonProperties,
            "secondaryButton": secondaryButton,
            "secondaryButtonProperties": secondaryButtonProperties,
            "alignment": alignment,
            "directionalLayoutMargins": directionalLayoutMargins,
            "background": background,
        ], displayStyle: .struct)
    }
}

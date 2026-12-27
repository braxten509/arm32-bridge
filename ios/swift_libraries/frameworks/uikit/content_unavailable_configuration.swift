// The message a screen shows while it has nothing else: empty, loading or nothing found.
//
// Used by view controllers and the unavailable content view.
// Uses UIKit's Objective-C configuration, which gives the first values and is what gets shown.
//
// Main parts, in order: the values, ready-made messages, state updates, the native object, then equality.

import Foundation

public struct UIContentUnavailableConfiguration: UIContentConfiguration, Hashable {
    public var image: UIImage?
    public var imageProperties: ImageProperties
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
    public var button: UIButton.Configuration = .plain()
    public var buttonProperties = ButtonProperties()
    public var secondaryButton: UIButton.Configuration = .plain()
    public var secondaryButtonProperties = ButtonProperties()
    public var alignment: Alignment = .center
    public var axesPreservingSuperviewLayoutMargins: UIAxis
    public var directionalLayoutMargins: NSDirectionalEdgeInsets
    public var imageToTextPadding: CGFloat
    public var textToSecondaryTextPadding: CGFloat
    public var textToButtonPadding: CGFloat
    public var buttonToSecondaryButtonPadding: CGFloat
    public var background: UIBackgroundConfiguration = .clear()
    /// The name of UIKit's class method that gave the first values; its object also words a search in vain.
    private let maker: String

    /// The values of the ready-made one that UIKit's class method of this name gives.
    private init(_ maker: String) {
        self.maker = maker
        let native = NativeConfiguration(makeUIKitObject("UIContentUnavailableConfiguration", factory: maker))
        image = native.get("image", or: nil)
        text = native.get("text", or: nil)
        secondaryText = native.get("secondaryText", or: nil)
        imageProperties = ImageProperties(native.part("imageProperties"))
        textProperties = TextProperties(native.part("textProperties"))
        secondaryTextProperties = TextProperties(native.part("secondaryTextProperties"))
        axesPreservingSuperviewLayoutMargins = UIAxis(
            rawValue: native.get("axesPreservingSuperviewLayoutMargins", or: UIAxis.both.rawValue))
        directionalLayoutMargins = native.insets("directionalLayoutMargins")
        imageToTextPadding = native.get("imageToTextPadding", or: 0)
        textToSecondaryTextPadding = native.get("textToSecondaryTextPadding", or: 0)
        textToButtonPadding = native.get("textToButtonPadding", or: 0)
        buttonToSecondaryButtonPadding = native.get("buttonToSecondaryButtonPadding", or: 0)
    }

    public static func empty() -> UIContentUnavailableConfiguration { Self("emptyConfiguration") }

    public static func loading() -> UIContentUnavailableConfiguration { Self("loadingConfiguration") }

    public static func search() -> UIContentUnavailableConfiguration { Self("searchConfiguration") }

    @MainActor public func makeContentView() -> any UIView & UIContentView {
        UIContentUnavailableView(configuration: self)
    }

    public func updated(for state: any UIConfigurationState) -> UIContentUnavailableConfiguration {
        let updated = NativeConfiguration(nativeObject())
            .updated("updatedConfigurationForState:", with: nativeConfigurationState(state))
        var result = self
        // Only a search without results changes: it names what was searched for.
        let words = updated.get("text", or: nil as String?)
        if words != text { result.text = words }
        return result
    }

    /// UIKit's Objective-C configuration with the same contents.
    func nativeObject() -> NSObject {
        var native = NativeConfiguration(makeUIKitObject("UIContentUnavailableConfiguration", factory: maker))
        native.set(image, for: "image")
        for (plain, styled, name) in [
            (text, attributedText, "text"), (secondaryText, secondaryAttributedText, "secondaryText"),
        ] {
            // Each of the two takes the other away, so the one that is there goes last.
            native.set(plain, for: name)
            if let styled { native.set(styled, for: name == "text" ? "attributedText" : "secondaryAttributedText") }
        }
        native.set(button.native.object, for: "button")
        native.set(secondaryButton.native.object, for: "secondaryButton")
        native.set(background.native.object, for: "background")
        native.set(alignment == .center ? 0 : 1, for: "alignment")
        native.set(axesPreservingSuperviewLayoutMargins.rawValue, for: "axesPreservingSuperviewLayoutMargins")
        native.setInsets(directionalLayoutMargins, for: "directionalLayoutMargins")
        native.set(imageToTextPadding, for: "imageToTextPadding")
        native.set(textToSecondaryTextPadding, for: "textToSecondaryTextPadding")
        native.set(textToButtonPadding, for: "textToButtonPadding")
        native.set(buttonToSecondaryButtonPadding, for: "buttonToSecondaryButtonPadding")
        native.changePart("imageProperties", imageProperties.give)
        native.changePart("textProperties", textProperties.give)
        native.changePart("secondaryTextProperties", secondaryTextProperties.give)
        native.changePart("buttonProperties", buttonProperties.give)
        native.changePart("secondaryButtonProperties", secondaryButtonProperties.give)
        return native.object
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

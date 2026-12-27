// Ways of writing that older programs use, and small conformances of UIKit values.
//
// Used by programs built for old systems, by font code, and by playgrounds.
// Uses the underlying UIKit calls.
//
// Main parts, in order: action sheets and alerts, traits for reading aloud, playgrounds, and fonts.

import Foundation

extension UIActionSheet {
    @MainActor @preconcurrency public convenience init(
        title: String?, delegate: (any UIActionSheetDelegate)?, cancelButtonTitle: String?,
        destructiveButtonTitle: String?, otherButtonTitles firstButtonTitle: String, _ moreButtonTitles: String...
    ) {
        self.init(frame: .zero)
        self.title = title ?? ""
        self.delegate = delegate
        if let destructiveButtonTitle { destructiveButtonIndex = addButton(withTitle: destructiveButtonTitle) }
        for name in [firstButtonTitle] + moreButtonTitles { _ = addButton(withTitle: name) }
        if let cancelButtonTitle { cancelButtonIndex = addButton(withTitle: cancelButtonTitle) }
    }
}

extension UIAlertView {
    @MainActor @preconcurrency public convenience init(
        title: String, message: String, delegate: (any UIAlertViewDelegate)?, cancelButtonTitle: String?,
        otherButtonTitles firstButtonTitle: String, _ moreButtonTitles: String...
    ) {
        self.init(frame: .zero)
        self.title = title
        self.message = message
        self.delegate = delegate
        if let cancelButtonTitle { cancelButtonIndex = addButton(withTitle: cancelButtonTitle) }
        for name in [firstButtonTitle] + moreButtonTitles { _ = addButton(withTitle: name) }
    }
}

extension UIAccessibilityTraits: OptionSet {}

extension UIView: __DefaultCustomPlaygroundQuickLookable {
    @MainActor @preconcurrency public var _defaultCustomPlaygroundQuickLook: PlaygroundQuickLook { .view(self) }
}

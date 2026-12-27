// Makes the configurations of context menus and edit menus.
//
// Used by games that show menus on long presses and text edits.
// Uses UIKit's Objective-C configurations.
//
// Main parts, in order: context menus, edit menus, then a document screen's background.

import Foundation
import ObjectiveC

extension UIContextMenuConfiguration {
    @_alwaysEmitIntoClient @MainActor @preconcurrency public convenience init(
        identifier: (any NSCopying)? = nil, previewProvider: UIContextMenuContentPreviewProvider? = nil,
        actionProvider: UIContextMenuActionProvider? = nil
    ) {
        self.init(__identifier: identifier, previewProvider: previewProvider, actionProvider: actionProvider)
    }
}

private var editIdentifierKey: UInt8 = 0

extension UIEditMenuConfiguration {
    @MainActor @preconcurrency public var identifier: AnyHashable {
        if let kept: AnyHashable = associatedValue(self, &editIdentifierKey) { return kept }
        let made = AnyHashable(UUID())
        associate(made, with: self, &editIdentifierKey)
        return made
    }

    @MainActor @preconcurrency public convenience init(identifier: AnyHashable?, sourcePoint: CGPoint) {
        let copied = identifier.flatMap { $0.base as AnyObject as? NSCopying }
        self.init(__identifier: copied, sourcePoint: sourcePoint)
        if let identifier { associate(identifier, with: self, &editIdentifierKey) }
    }
}

extension UIDocumentViewController.LaunchOptions {
    @MainActor @preconcurrency public var background: UIBackgroundConfiguration {
        get {
            guard responds(to: NSSelectorFromString("background")),
                let current = value(forKey: "background") as? NSObject
            else { return .clear() }
            return UIBackgroundConfiguration(native: current)
        }
        set { setIfTaken(self, "background", newValue.native.object) }
    }
}

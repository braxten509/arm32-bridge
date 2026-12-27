// Menu parts made in one call, with everything that can be left out.
//
// Used by games and by our SwiftUI.
// Uses the makers of `plain_menu_parts.swift` and sets the rest afterwards.
//
// Main parts, in order: actions, menus, commands, and commands with keys.

@_exported import UIKit

@available(iOS 13.0, *)
extension UIAction {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", image: UIImage? = nil, identifier: UIAction.Identifier? = nil,
        discoverabilityTitle: String? = nil, attributes: UIMenuElement.Attributes = [],
        state: UIMenuElement.State = .off, handler: @escaping UIActionHandler
    ) {
        self.init(made: plainAction(title, image, identifier, handler))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }

    @available(iOS 15.0, *)
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, identifier: UIAction.Identifier? = nil,
        discoverabilityTitle: String? = nil, attributes: UIMenuElement.Attributes = [],
        state: UIMenuElement.State = .off, handler: @escaping UIActionHandler
    ) {
        self.init(made: plainAction(title, image, identifier, handler))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
        self.subtitle = subtitle
    }

    @available(iOS 17.0, *)
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, selectedImage: UIImage? = nil,
        identifier: UIAction.Identifier? = nil, discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off,
        handler: @escaping UIActionHandler
    ) {
        self.init(made: plainAction(title, image, identifier, handler))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
        self.subtitle = subtitle
        self.selectedImage = selectedImage
    }
}

@available(iOS 13.0, *)
extension UIMenu {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", image: UIImage? = nil, identifier: UIMenu.Identifier? = nil,
        options: UIMenu.Options = [], children: [UIMenuElement] = []
    ) {
        self.init(made: plainMenu(title, image, identifier, options, children))
    }

    @available(iOS 15.0, *)
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, identifier: UIMenu.Identifier? = nil,
        options: UIMenu.Options = [], children: [UIMenuElement] = []
    ) {
        self.init(made: plainMenu(title, image, identifier, options, children))
        self.subtitle = subtitle
    }
}

@available(iOS 13.0, *)
extension UICommand {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", image: UIImage? = nil, action: Selector, propertyList: Any? = nil,
        alternates: [UICommandAlternate] = [], discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off
    ) {
        self.init(made: plainCommand(title, image, action, propertyList, alternates))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }
}

@available(iOS 13.0, *)
extension UIKeyCommand {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", image: UIImage? = nil, action: Selector, input: String,
        modifierFlags: UIKeyModifierFlags = [], propertyList: Any? = nil, alternates: [UICommandAlternate] = [],
        discoverabilityTitle: String? = nil, attributes: UIMenuElement.Attributes = [],
        state: UIMenuElement.State = .off
    ) {
        self.init(made: plainKeyCommand(title, image, action, input, modifierFlags, propertyList, alternates))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }
}

@available(iOS 27.0, *)
extension UIAction {
    @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, selectedImage: UIImage? = nil,
        preferredImageVisibility: UIMenuElement.ImageVisibility = .automatic,
        identifier: UIAction.Identifier? = nil, discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off,
        handler: @escaping UIActionHandler
    ) {
        self.init(made: plainAction(title, image, identifier, handler))
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
        self.subtitle = subtitle
        self.selectedImage = selectedImage
        self.preferredImageVisibility = preferredImageVisibility
    }
}

@available(iOS 16.0, *)
extension UIMenu {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, identifier: UIMenu.Identifier? = nil,
        options: UIMenu.Options = [], preferredElementSize: UIMenu.ElementSize = .automatic,
        children: [UIMenuElement] = []
    ) {
        self.init(made: plainMenu(title, image, identifier, options, children))
        self.subtitle = subtitle
        self.preferredElementSize = preferredElementSize
    }

    @available(iOS 27.0, *)
    @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil,
        preferredImageVisibility: UIMenuElement.ImageVisibility = .automatic,
        identifier: UIMenu.Identifier? = nil, options: UIMenu.Options = [],
        preferredElementSize: UIMenu.ElementSize = .automatic, children: [UIMenuElement] = []
    ) {
        self.init(made: plainMenu(title, image, identifier, options, children))
        self.subtitle = subtitle
        self.preferredImageVisibility = preferredImageVisibility
        self.preferredElementSize = preferredElementSize
    }
}

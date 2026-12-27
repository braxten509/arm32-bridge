// Menu parts made in one call that also choose whether their pictures show.
//
// Used by apps with menus, keyboard commands, and context menus.
// Uses the makers of `menus.swift` and sets the rest afterwards.
//
// Main parts, in order: menus, commands, commands with keys, and context menus.

import Foundation

extension UICommand {
    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, action: Selector,
        propertyList: Any? = nil, alternates: [UICommandAlternate] = [], discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off
    ) {
        self.init(title: title, image: image, action: action, propertyList: propertyList, alternates: alternates)
        self.subtitle = subtitle
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }

    @_disfavoredOverload @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, selectedImage: UIImage? = nil,
        action: Selector, propertyList: Any? = nil, alternates: [UICommandAlternate] = [],
        discoverabilityTitle: String? = nil, attributes: UIMenuElement.Attributes = [],
        state: UIMenuElement.State = .off
    ) {
        self.init(title: title, image: image, action: action, propertyList: propertyList, alternates: alternates)
        self.subtitle = subtitle
        self.selectedImage = selectedImage
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }

    @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, selectedImage: UIImage? = nil,
        preferredImageVisibility: UIMenuElement.ImageVisibility = .automatic, action: Selector,
        propertyList: Any? = nil, alternates: [UICommandAlternate] = [], discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], state: UIMenuElement.State = .off
    ) {
        self.init(title: title, image: image, action: action, propertyList: propertyList, alternates: alternates)
        self.subtitle = subtitle
        self.selectedImage = selectedImage
        self.preferredImageVisibility = preferredImageVisibility
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }
}

extension UIKeyCommand {
    @MainActor @preconcurrency public convenience init(
        title: String = "", subtitle: String? = nil, image: UIImage? = nil, selectedImage: UIImage? = nil,
        preferredImageVisibility: UIMenuElement.ImageVisibility = .automatic, action: Selector, input: String,
        modifierFlags: UIKeyModifierFlags = [], propertyList: Any? = nil, alternates: [UICommandAlternate] = [],
        discoverabilityTitle: String? = nil, attributes: UIMenuElement.Attributes = [],
        state: UIMenuElement.State = .off
    ) {
        self.init(
            title: title, image: image, action: action, input: input, modifierFlags: modifierFlags,
            propertyList: propertyList, alternates: alternates)
        self.subtitle = subtitle
        self.selectedImage = selectedImage
        self.preferredImageVisibility = preferredImageVisibility
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
        self.state = state
    }
}

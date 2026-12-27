// Changes a configuration makes to colors and text attributes just before drawing.
//
// Used by background, button, list content and cell configurations.
// Uses a private object so that two transformers can be told apart.
//
// Main parts, in order: color transformers and text attribute transformers.

import Foundation

public struct UIConfigurationColorTransformer {
    public let transform: (UIColor) -> UIColor
    private let token: NSObject?
    let identity: ObjectIdentifier

    public init(_ transform: @escaping (UIColor) -> UIColor) {
        let token = NSObject()
        self.token = token
        identity = ObjectIdentifier(token)
        self.transform = transform
    }

    init(_ transform: @escaping (UIColor) -> UIColor, identity: ObjectIdentifier) {
        token = nil
        self.identity = identity
        self.transform = transform
    }

    public func callAsFunction(_ input: UIColor) -> UIColor { transform(input) }

    public static let grayscale = UIConfigurationColorTransformer { input in grayColor(input) }
    public static let preferredTint = UIConfigurationColorTransformer { input in input }
    public static let monochromeTint = UIConfigurationColorTransformer { input in grayColor(input) }
}

private func grayColor(_ input: UIColor) -> UIColor {
    UIColor { traits in
        let color = input.resolvedColor(with: traits)
        var red: CGFloat = 0
        var green: CGFloat = 0
        var blue: CGFloat = 0
        var alpha: CGFloat = 0
        guard color.getRed(&red, green: &green, blue: &blue, alpha: &alpha) else { return color }
        return UIColor(white: 0.299 * red + 0.587 * green + 0.114 * blue, alpha: alpha)
    }
}

public struct UIConfigurationTextAttributesTransformer {
    public let transform: (AttributeContainer) -> AttributeContainer
    private let token: NSObject
    var identity: ObjectIdentifier { ObjectIdentifier(token) }

    public init(_ transform: @escaping (AttributeContainer) -> AttributeContainer) {
        self.transform = transform
        token = NSObject()
    }

    public func callAsFunction(_ input: AttributeContainer) -> AttributeContainer { transform(input) }
}

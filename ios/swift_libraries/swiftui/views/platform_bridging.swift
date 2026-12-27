// Converts settings and colors between SwiftUI and UIKit.
//
// Used by programs that pass values between the two toolkits.
// Uses UIKit traits when resolving colors.
//
// Main parts, in order: layout direction, size class, appearance, and color.

import UIKit

extension LayoutDirection {
    public init?(_ direction: UITraitEnvironmentLayoutDirection) {
        switch direction {
        case .leftToRight: self = .leftToRight
        case .rightToLeft: self = .rightToLeft
        default: return nil
        }
    }
}

extension UITraitEnvironmentLayoutDirection {
    public init(_ direction: LayoutDirection) {
        self = direction == .rightToLeft ? .rightToLeft : .leftToRight
    }
}

extension UserInterfaceSizeClass {
    public init?(_ sizeClass: UIUserInterfaceSizeClass) {
        switch sizeClass {
        case .compact: self = .compact
        case .regular: self = .regular
        default: return nil
        }
    }
}

extension UIUserInterfaceSizeClass {
    public init(_ sizeClass: UserInterfaceSizeClass?) {
        switch sizeClass {
        case .compact: self = .compact
        case .regular: self = .regular
        case nil: self = .unspecified
        }
    }
}

extension UIUserInterfaceStyle {
    public init(_ colorScheme: ColorScheme?) {
        switch colorScheme {
        case .light: self = .light
        case .dark: self = .dark
        case nil: self = .unspecified
        }
    }
}

extension UIColor {
    public convenience init(_ color: Color) {
        self.init(dynamicProvider: { traits in
            var environment = EnvironmentValues()
            environment.colorScheme = traits.userInterfaceStyle == .dark ? .dark : .light
            if let direction = LayoutDirection(traits.layoutDirection) {
                environment.layoutDirection = direction
            }
            return color.provider.uiColor(environment)
        })
    }
}

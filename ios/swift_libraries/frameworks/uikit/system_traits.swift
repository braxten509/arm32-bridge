// Describes the trait values stored by UIKit for display and layout.
//
// Used by code that reads and writes traits by type.
// Uses the native trait collection for system values.
//
// Main parts, in order: system definitions and named mutable properties.

import Foundation
import CoreGraphics

public struct UITraitTabAccessoryEnvironment: UITraitDefinition {
    public static let defaultValue: UITabAccessory.Environment = UITabAccessory.Environment(rawValue: 0)!
    public static let name = "tabAccessoryEnvironment"
    public static let identifier = "UITraitTabAccessoryEnvironment"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var tabAccessoryEnvironment: UITabAccessory.Environment {
        get { self[UITraitTabAccessoryEnvironment.self] }
        set { self[UITraitTabAccessoryEnvironment.self] = newValue }
    }
}

public struct UITraitUserInterfaceIdiom: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceIdiom = UITraitCollection().userInterfaceIdiom
    public static let name = "userInterfaceIdiom"
    public static let identifier = "UITraitUserInterfaceIdiom"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var userInterfaceIdiom: UIUserInterfaceIdiom {
        get { self[UITraitUserInterfaceIdiom.self] }
        set { self[UITraitUserInterfaceIdiom.self] = newValue }
    }
}

extension UITraitUserInterfaceIdiom: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.userInterfaceIdiom }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(userInterfaceIdiom: value)
    }
}

public struct UITraitUserInterfaceStyle: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceStyle = UITraitCollection().userInterfaceStyle
    public static let name = "userInterfaceStyle"
    public static let identifier = "UITraitUserInterfaceStyle"
    public static let affectsColorAppearance = true
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var userInterfaceStyle: UIUserInterfaceStyle {
        get { self[UITraitUserInterfaceStyle.self] }
        set { self[UITraitUserInterfaceStyle.self] = newValue }
    }
}

extension UITraitUserInterfaceStyle: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.userInterfaceStyle }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(userInterfaceStyle: value)
    }
}

public struct UITraitLayoutDirection: UITraitDefinition {
    public static let defaultValue: UITraitEnvironmentLayoutDirection = UITraitCollection().layoutDirection
    public static let name = "layoutDirection"
    public static let identifier = "UITraitLayoutDirection"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var layoutDirection: UITraitEnvironmentLayoutDirection {
        get { self[UITraitLayoutDirection.self] }
        set { self[UITraitLayoutDirection.self] = newValue }
    }
}

extension UITraitLayoutDirection: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.layoutDirection }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(layoutDirection: value)
    }
}

public struct UITraitDisplayScale: UITraitDefinition {
    public static let defaultValue: CGFloat = UITraitCollection().displayScale
    public static let name = "displayScale"
    public static let identifier = "UITraitDisplayScale"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var displayScale: CGFloat {
        get { self[UITraitDisplayScale.self] }
        set { self[UITraitDisplayScale.self] = newValue }
    }
}

extension UITraitDisplayScale: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.displayScale }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(displayScale: value)
    }
}

public struct UITraitHorizontalSizeClass: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceSizeClass = UITraitCollection().horizontalSizeClass
    public static let name = "horizontalSizeClass"
    public static let identifier = "UITraitHorizontalSizeClass"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var horizontalSizeClass: UIUserInterfaceSizeClass {
        get { self[UITraitHorizontalSizeClass.self] }
        set { self[UITraitHorizontalSizeClass.self] = newValue }
    }
}

extension UITraitHorizontalSizeClass: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.horizontalSizeClass }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(horizontalSizeClass: value)
    }
}

public struct UITraitVerticalSizeClass: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceSizeClass = UITraitCollection().verticalSizeClass
    public static let name = "verticalSizeClass"
    public static let identifier = "UITraitVerticalSizeClass"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var verticalSizeClass: UIUserInterfaceSizeClass {
        get { self[UITraitVerticalSizeClass.self] }
        set { self[UITraitVerticalSizeClass.self] = newValue }
    }
}

extension UITraitVerticalSizeClass: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.verticalSizeClass }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(verticalSizeClass: value)
    }
}

public struct UITraitForceTouchCapability: UITraitDefinition {
    public static let defaultValue: UIForceTouchCapability = UITraitCollection().forceTouchCapability
    public static let name = "forceTouchCapability"
    public static let identifier = "UITraitForceTouchCapability"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var forceTouchCapability: UIForceTouchCapability {
        get { self[UITraitForceTouchCapability.self] }
        set { self[UITraitForceTouchCapability.self] = newValue }
    }
}

extension UITraitForceTouchCapability: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.forceTouchCapability }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(forceTouchCapability: value)
    }
}

public struct UITraitPreferredContentSizeCategory: UITraitDefinition {
    public static let defaultValue: UIContentSizeCategory = UITraitCollection().preferredContentSizeCategory
    public static let name = "preferredContentSizeCategory"
    public static let identifier = "UITraitPreferredContentSizeCategory"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var preferredContentSizeCategory: UIContentSizeCategory {
        get { self[UITraitPreferredContentSizeCategory.self] }
        set { self[UITraitPreferredContentSizeCategory.self] = newValue }
    }
}

extension UITraitPreferredContentSizeCategory: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.preferredContentSizeCategory }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(preferredContentSizeCategory: value)
    }
}

public struct UITraitDisplayGamut: UITraitDefinition {
    public static let defaultValue: UIDisplayGamut = UITraitCollection().displayGamut
    public static let name = "displayGamut"
    public static let identifier = "UITraitDisplayGamut"
    public static let affectsColorAppearance = true
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var displayGamut: UIDisplayGamut {
        get { self[UITraitDisplayGamut.self] }
        set { self[UITraitDisplayGamut.self] = newValue }
    }
}

extension UITraitDisplayGamut: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.displayGamut }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(displayGamut: value)
    }
}

public struct UITraitAccessibilityContrast: UITraitDefinition {
    public static let defaultValue: UIAccessibilityContrast = UITraitCollection().accessibilityContrast
    public static let name = "accessibilityContrast"
    public static let identifier = "UITraitAccessibilityContrast"
    public static let affectsColorAppearance = true
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var accessibilityContrast: UIAccessibilityContrast {
        get { self[UITraitAccessibilityContrast.self] }
        set { self[UITraitAccessibilityContrast.self] = newValue }
    }
}

extension UITraitAccessibilityContrast: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.accessibilityContrast }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(accessibilityContrast: value)
    }
}

public struct UITraitUserInterfaceLevel: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceLevel = UITraitCollection().userInterfaceLevel
    public static let name = "userInterfaceLevel"
    public static let identifier = "UITraitUserInterfaceLevel"
    public static let affectsColorAppearance = true
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var userInterfaceLevel: UIUserInterfaceLevel {
        get { self[UITraitUserInterfaceLevel.self] }
        set { self[UITraitUserInterfaceLevel.self] = newValue }
    }
}

extension UITraitUserInterfaceLevel: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.userInterfaceLevel }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(userInterfaceLevel: value)
    }
}

public struct UITraitLegibilityWeight: UITraitDefinition {
    public static let defaultValue: UILegibilityWeight = UITraitCollection().legibilityWeight
    public static let name = "legibilityWeight"
    public static let identifier = "UITraitLegibilityWeight"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var legibilityWeight: UILegibilityWeight {
        get { self[UITraitLegibilityWeight.self] }
        set { self[UITraitLegibilityWeight.self] = newValue }
    }
}

extension UITraitLegibilityWeight: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.legibilityWeight }

    static func collection(with value: Any) -> UITraitCollection? {
        guard let value = value as? Value else { return nil }
        return UITraitCollection(legibilityWeight: value)
    }
}

public struct UITraitImageDynamicRange: UITraitDefinition {
    public static let defaultValue: UIImage.DynamicRange = UIImage.DynamicRange.unspecified
    public static let name = "imageDynamicRange"
    public static let identifier = "UITraitImageDynamicRange"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var imageDynamicRange: UIImage.DynamicRange {
        get { self[UITraitImageDynamicRange.self] }
        set { self[UITraitImageDynamicRange.self] = newValue }
    }
}

public struct UITraitSceneCaptureState: UITraitDefinition {
    public static let defaultValue: UISceneCaptureState = UISceneCaptureState.unspecified
    public static let name = "sceneCaptureState"
    public static let identifier = "UITraitSceneCaptureState"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var sceneCaptureState: UISceneCaptureState {
        get { self[UITraitSceneCaptureState.self] }
        set { self[UITraitSceneCaptureState.self] = newValue }
    }
}

public struct UITraitTypesettingLanguage: UITraitDefinition {
    public static let defaultValue: Locale.Language? = nil
    public static let name = "typesettingLanguage"
    public static let identifier = "UITraitTypesettingLanguage"
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var typesettingLanguage: Locale.Language? {
        get { self[UITraitTypesettingLanguage.self] }
        set { self[UITraitTypesettingLanguage.self] = newValue }
    }
}

public struct UITraitResolvesNaturalAlignmentWithBaseWritingDirection: UITraitDefinition {
    public static let defaultValue: Bool? = nil
    public static let name = "resolvesNaturalAlignmentWithBaseWritingDirection"
    public static let identifier = "UITraitResolvesNaturalAlignmentWithBaseWritingDirection"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var resolvesNaturalAlignmentWithBaseWritingDirection: Bool {
        get { self[UITraitResolvesNaturalAlignmentWithBaseWritingDirection.self] ?? false }
        set { self[UITraitResolvesNaturalAlignmentWithBaseWritingDirection.self] = newValue }
    }
}

public struct UITraitSystemPrefersReducedResourceUsage: UITraitDefinition {
    public static let defaultValue: Bool = false
    public static let name = "systemPrefersReducedResourceUsage"
    public static let identifier = "UITraitSystemPrefersReducedResourceUsage"
    public static let affectsColorAppearance = false
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var systemPrefersReducedResourceUsage: Bool {
        get { self[UITraitSystemPrefersReducedResourceUsage.self] }
        set { self[UITraitSystemPrefersReducedResourceUsage.self] = newValue }
    }
}

public struct UITraitHDRHeadroomUsageLimit: UITraitDefinition {
    public static let defaultValue: UIHDRHeadroomUsageLimit = UIHDRHeadroomUsageLimit(rawValue: -1)!
    public static let name = "headroomUsageLimit"
    public static let identifier = "UITraitHDRHeadroomUsageLimit"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var headroomUsageLimit: UIHDRHeadroomUsageLimit {
        get { self[UITraitHDRHeadroomUsageLimit.self] }
        set { self[UITraitHDRHeadroomUsageLimit.self] = newValue }
    }
}

public struct UITraitNavigationTitleAlignment: UITraitDefinition {
    public static let defaultValue: UINavigationItem.TitleAlignment = UINavigationItem.TitleAlignment(rawValue: 0)!
    public static let name = "navigationTitleAlignment"
    public static let identifier = "UITraitNavigationTitleAlignment"
    public static let _defaultValueRepresentsUnspecified = true
}

extension UIMutableTraits {
    public var navigationTitleAlignment: UINavigationItem.TitleAlignment {
        get { self[UITraitNavigationTitleAlignment.self] }
        set { self[UITraitNavigationTitleAlignment.self] = newValue }
    }
}

public struct UITraitSplitViewControllerLayoutEnvironment: UITraitDefinition {
    public static let defaultValue: UISplitViewController.LayoutEnvironment =
        UISplitViewController.LayoutEnvironment(rawValue: 0)!
    public static let name = "splitViewControllerLayoutEnvironment"
    public static let identifier = "UITraitSplitViewControllerLayoutEnvironment"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var splitViewControllerLayoutEnvironment: UISplitViewController.LayoutEnvironment {
        get { self[UITraitSplitViewControllerLayoutEnvironment.self] }
        set { self[UITraitSplitViewControllerLayoutEnvironment.self] = newValue }
    }
}

public struct UITraitListEnvironment: UITraitDefinition {
    public static let defaultValue: UIListEnvironment = UIListEnvironment(rawValue: 0)!
    public static let name = "listEnvironment"
    public static let identifier = "UITraitListEnvironment"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var listEnvironment: UIListEnvironment {
        get { self[UITraitListEnvironment.self] }
        set { self[UITraitListEnvironment.self] = newValue }
    }
}

public struct UITraitActiveAppearance: UITraitDefinition {
    public static let defaultValue: UIUserInterfaceActiveAppearance = UIUserInterfaceActiveAppearance(rawValue: -1)!
    public static let name = "activeAppearance"
    public static let identifier = "UITraitActiveAppearance"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var activeAppearance: UIUserInterfaceActiveAppearance {
        get { self[UITraitActiveAppearance.self] }
        set { self[UITraitActiveAppearance.self] = newValue }
    }
}

public struct UITraitToolbarItemPresentationSize: UITraitDefinition {
    public static let defaultValue: UINSToolbarItemPresentationSize = UINSToolbarItemPresentationSize(rawValue: -1)!
    public static let name = "toolbarItemPresentationSize"
    public static let identifier = "UITraitToolbarItemPresentationSize"
    public static let affectsColorAppearance = false
    public static let _defaultValueRepresentsUnspecified = true
    public static let _isPrivate = false
}

extension UIMutableTraits {
    public var toolbarItemPresentationSize: UINSToolbarItemPresentationSize {
        get { self[UITraitToolbarItemPresentationSize.self] }
        set { self[UITraitToolbarItemPresentationSize.self] = newValue }
    }
}

/// The system holds this one itself, but has no call that makes a collection with a chosen value.
extension UITraitActiveAppearance: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.activeAppearance }
    static func collection(with value: Any) -> UITraitCollection? { nil }
}

/// The system holds this one itself, but has no call that makes a collection with a chosen value.
extension UITraitSceneCaptureState: NativeTrait {
    static func read(from collection: UITraitCollection) -> Any { collection.sceneCaptureState }
    static func collection(with value: Any) -> UITraitCollection? { nil }
}

let systemTraitDefinitions: [UITrait] = [
    UITraitActiveAppearance.self,
    UITraitToolbarItemPresentationSize.self,
    UITraitTabAccessoryEnvironment.self,
    UITraitUserInterfaceIdiom.self,
    UITraitUserInterfaceStyle.self,
    UITraitLayoutDirection.self,
    UITraitDisplayScale.self,
    UITraitHorizontalSizeClass.self,
    UITraitVerticalSizeClass.self,
    UITraitForceTouchCapability.self,
    UITraitPreferredContentSizeCategory.self,
    UITraitDisplayGamut.self,
    UITraitAccessibilityContrast.self,
    UITraitUserInterfaceLevel.self,
    UITraitLegibilityWeight.self,
    UITraitImageDynamicRange.self,
    UITraitSceneCaptureState.self,
    UITraitTypesettingLanguage.self,
    UITraitResolvesNaturalAlignmentWithBaseWritingDirection.self,
    UITraitSystemPrefersReducedResourceUsage.self,
    UITraitHDRHeadroomUsageLimit.self,
    UITraitNavigationTitleAlignment.self,
    UITraitSplitViewControllerLayoutEnvironment.self,
    UITraitListEnvironment.self,
]

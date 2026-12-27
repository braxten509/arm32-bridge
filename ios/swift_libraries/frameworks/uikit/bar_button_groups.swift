// Groups of bar button items that stay, move or give way when a bar runs out of room.
//
// Used by games that customize navigation bars.
// Uses UIKit's Objective-C group makers.
//
// Main parts, in order: the group makers, then the group one item makes for itself.

import Foundation

extension UIBarButtonItemGroup {
    @MainActor @preconcurrency public class func fixedGroup(
        representativeItem: UIBarButtonItem? = nil, items: [UIBarButtonItem]
    ) -> UIBarButtonItemGroup {
        let (objectClass, selector, code) = nativeMaker(
            "UIBarButtonItemGroup", "fixedGroupWithRepresentativeItem:items:")
        typealias Call = @convention(c) (AnyClass, Selector, AnyObject?, NSArray) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(objectClass, selector, representativeItem, items as NSArray)
        return made.takeUnretainedValue() as! UIBarButtonItemGroup
    }

    @MainActor @preconcurrency public class func movableGroup(
        customizationIdentifier: String, representativeItem: UIBarButtonItem? = nil, items: [UIBarButtonItem]
    ) -> UIBarButtonItemGroup {
        let (objectClass, selector, code) = nativeMaker(
            "UIBarButtonItemGroup", "movableGroupWithCustomizationIdentifier:representativeItem:items:")
        typealias Call = @convention(c) (AnyClass, Selector, NSString, AnyObject?, NSArray) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(
            objectClass, selector, customizationIdentifier as NSString, representativeItem, items as NSArray)
        return made.takeUnretainedValue() as! UIBarButtonItemGroup
    }

    @MainActor @preconcurrency public class func optionalGroup(
        customizationIdentifier: String, isInDefaultCustomization: Bool = true,
        representativeItem: UIBarButtonItem? = nil, items: [UIBarButtonItem]
    ) -> UIBarButtonItemGroup {
        let (objectClass, selector, code) = nativeMaker(
            "UIBarButtonItemGroup",
            "optionalGroupWithCustomizationIdentifier:inDefaultCustomization:representativeItem:items:")
        typealias Call = @convention(c) (AnyClass, Selector, NSString, Bool, AnyObject?, NSArray) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(
            objectClass, selector, customizationIdentifier as NSString, isInDefaultCustomization, representativeItem,
            items as NSArray)
        return made.takeUnretainedValue() as! UIBarButtonItemGroup
    }
}

extension UIBarButtonItem {
    @MainActor @preconcurrency public func creatingOptionalGroup(
        customizationIdentifier: String, isInDefaultCustomization: Bool = true
    ) -> UIBarButtonItemGroup {
        .optionalGroup(
            customizationIdentifier: customizationIdentifier, isInDefaultCustomization: isInDefaultCustomization,
            items: [self])
    }
}

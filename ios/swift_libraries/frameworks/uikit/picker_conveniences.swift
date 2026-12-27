// Small Swift additions to the calendar view, paste button and font picker.
//
// Used by games that show those controls.
// Uses UIKit's Objective-C decoration, paste and font picker configurations.
//
// Main parts, in order: calendar decorations, the paste button's corners, the font picker's languages.

import Foundation
import ObjectiveC

extension UICalendarView.Decoration {
    @MainActor @preconcurrency public static func `default`(
        color: UIColor? = nil, size: UICalendarView.DecorationSize = .medium
    ) -> UICalendarView.Decoration {
        let (objectClass, selector, code) = nativeMaker("UICalendarViewDecoration", "decorationWithColor:size:")
        typealias Call = @convention(c) (AnyClass, Selector, UIColor?, Int) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(objectClass, selector, color, Int(size.rawValue))
        return made.takeUnretainedValue() as! UICalendarView.Decoration
    }

    @MainActor @preconcurrency public static func image(
        _ image: UIImage?, color: UIColor? = nil, size: UICalendarView.DecorationSize = .medium
    ) -> UICalendarView.Decoration {
        let (objectClass, selector, code) = nativeMaker("UICalendarViewDecoration", "decorationWithImage:color:size:")
        typealias Call = @convention(c) (AnyClass, Selector, UIImage?, UIColor?, Int) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(objectClass, selector, image, color, Int(size.rawValue))
        return made.takeUnretainedValue() as! UICalendarView.Decoration
    }
}

private var cornerStyleKey: UInt8 = 0

extension UIPasteControl.Configuration {
    @MainActor @preconcurrency public var cornerStyle: UIButton.Configuration.CornerStyle {
        get { associatedValue(self, &cornerStyleKey) ?? .dynamic }
        set {
            associate(newValue, with: self, &cornerStyleKey)
            setIfTaken(self, "cornerStyle", newValue.ordinal)
        }
    }
}

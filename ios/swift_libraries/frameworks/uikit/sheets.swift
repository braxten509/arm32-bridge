// The parts of a sheet that only read well in Swift: its corners and heights of one's own.
//
// Used by games and by our SwiftUI.
// Uses the Objective-C calls that UIKit names for Swift to wrap.
//
// Main parts, in order: a height made by the program, and the radius of the corners.

@_exported import UIKit

@available(iOS 16.0, *)
extension UISheetPresentationController.Detent {
    /// A height the resolver works out from the room there is; nil leaves the height out.
    @MainActor @preconcurrency public static func custom(
        identifier: UISheetPresentationController.Detent.Identifier? = nil,
        resolver: @escaping (_ context: any UISheetPresentationControllerDetentResolutionContext) -> CGFloat?
    ) -> UISheetPresentationController.Detent {
        return __customDetent(withIdentifier: identifier) { context in
            resolver(context) ?? __UISheetPresentationControllerDetentInactive
        }
    }

    @MainActor @preconcurrency public func resolvedValue(
        in context: any UISheetPresentationControllerDetentResolutionContext
    ) -> CGFloat? {
        let height = __resolvedValue(in: context)
        return height == __UISheetPresentationControllerDetentInactive ? nil : height
    }
}

@available(iOS 15.0, *)
extension UISheetPresentationController {
    /// The radius of the top corners; nil means the system's own.
    @MainActor @preconcurrency public var preferredCornerRadius: CGFloat? {
        get {
            let radius = __preferredCornerRadius
            return radius == __UISheetPresentationControllerAutomaticDimension ? nil : radius
        }
        set { __preferredCornerRadius = newValue ?? __UISheetPresentationControllerAutomaticDimension }
    }
}

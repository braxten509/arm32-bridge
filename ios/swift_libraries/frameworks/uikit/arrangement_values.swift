// Says how a controller places its two views: one over the other, or side by side.
//
// Used by arrangement view controllers.
// Uses nothing but UIKit's axes and edges.
//
// Main parts, in order: the overlay arrangement and the split arrangement.

import Foundation
import CoreGraphics

public struct UIOverlayArrangement {
    public struct ViewProperties {
        public var edge: NSDirectionalRectEdge
    }

    private(set) var allowedAxes: UIAxis = [.horizontal, .vertical]
    private(set) var primary = ViewProperties(edge: .bottom)
    private(set) var secondary = ViewProperties(edge: .bottom)

    public init() {}

    public var defaultViewProperties: UIOverlayArrangement.ViewProperties { ViewProperties(edge: .bottom) }

    public mutating func setViewProperties(
        _ properties: UIOverlayArrangement.ViewProperties,
        for placement: UIArrangementViewController.ViewPlacement
    ) {
        if placement == .primary { primary = properties } else { secondary = properties }
    }

    public func axes(_ axes: UIAxis) -> UIOverlayArrangement {
        var changed = self
        changed.allowedAxes = axes
        return changed
    }
}

extension UIArrangementViewController.Arrangement where Self == UIOverlayArrangement {
    @_alwaysEmitIntoClient public static var overlay: UIOverlayArrangement { .init() }
}

public struct UISplitArrangement {
    public struct Dimension: Equatable, Hashable, Sendable {
        enum Measure: Hashable, Sendable {
            case automatic
            case intrinsic
            case fractional(CGFloat)
            case absolute(CGFloat)
        }

        let measure: Measure

        public static var automatic: UISplitArrangement.Dimension { Dimension(measure: .automatic) }
        public static var intrinsic: UISplitArrangement.Dimension { Dimension(measure: .intrinsic) }

        public static func fractional(_ dimension: CGFloat) -> UISplitArrangement.Dimension {
            Dimension(measure: .fractional(dimension))
        }

        public static func absolute(_ dimension: CGFloat) -> UISplitArrangement.Dimension {
            Dimension(measure: .absolute(dimension))
        }
    }

    public struct DimensionRange: Equatable, Hashable, Sendable {
        public var minimum: UISplitArrangement.Dimension
        public var preferred: UISplitArrangement.Dimension
        public var maximum: UISplitArrangement.Dimension

        public init() {
            minimum = .automatic
            preferred = .automatic
            maximum = .automatic
        }
    }

    public struct ViewProperties {
        public var width: UISplitArrangement.DimensionRange
        public var height: UISplitArrangement.DimensionRange
        public var layoutPriority: CGFloat
    }

    private(set) var allowedAxes: UIAxis = [.horizontal, .vertical]
    private(set) var primary: ViewProperties
    private(set) var secondary: ViewProperties

    public init() {
        let usual = ViewProperties(width: DimensionRange(), height: DimensionRange(), layoutPriority: 0)
        primary = usual
        secondary = usual
    }

    public var defaultViewProperties: UISplitArrangement.ViewProperties {
        ViewProperties(width: DimensionRange(), height: DimensionRange(), layoutPriority: 0)
    }

    public mutating func setViewProperties(
        _ properties: UISplitArrangement.ViewProperties,
        for placement: UIArrangementViewController.ViewPlacement
    ) {
        if placement == .primary { primary = properties } else { secondary = properties }
    }

    public func axes(_ axes: UIAxis) -> UISplitArrangement {
        var changed = self
        changed.allowedAxes = axes
        return changed
    }
}

extension UIArrangementViewController.Arrangement where Self == UISplitArrangement {
    @_alwaysEmitIntoClient public static var split: UISplitArrangement { .init() }
}

extension UIOverlayArrangement: UIArrangementViewController.Arrangement {}

extension UISplitArrangement: UIArrangementViewController.Arrangement {}

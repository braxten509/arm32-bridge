// Makes pointer styles, regions, and the small marks drawn beside a pointer.
//
// Used by views and buttons that change the pointer.
// Uses the refined Objective-C makers and the Swift pointer values.
//
// Main parts, in order: accessories, styles, regions, the button's provider, and two source rects.

import Foundation
import CoreGraphics
import ObjectiveC

@objc private protocol PointerArrowMaker {
    /// The position is two numbers, offset and angle, laid out like a size.
    @objc optional static func arrowAccessoryWithPosition(_ position: CGSize) -> AnyObject
}

extension UIPointerAccessory {
    public struct Position: Sendable {
        public static let defaultOffset: CGFloat = 4

        public var offset: CGFloat
        public var angle: CGFloat

        public init(offset: CGFloat = Position.defaultOffset, angle: CGFloat = 0) {
            self.offset = offset
            self.angle = angle
        }

        public static var top: Position { Position(angle: 0) }
        public static var topRight: Position { Position(angle: .pi / 4) }
        public static var right: Position { Position(angle: .pi / 2) }
        public static var bottomRight: Position { Position(angle: .pi * 3 / 4) }
        public static var bottom: Position { Position(angle: .pi) }
        public static var bottomLeft: Position { Position(angle: .pi * 5 / 4) }
        public static var left: Position { Position(angle: .pi * 3 / 2) }
        public static var topLeft: Position { Position(angle: .pi * 7 / 4) }
    }

    @MainActor @preconcurrency public convenience init(
        _ shape: UIPointerShape, position: UIPointerAccessory.Position
    ) {
        self.init(
            __shape: shape._bridgeToObjectiveC(),
            position: __UIPointerAccessoryPosition(offset: position.offset, angle: position.angle))
    }

    @MainActor @preconcurrency public class func arrow(_ position: UIPointerAccessory.Position) -> Self {
        let type: AnyClass = self
        let made = type.arrowAccessoryWithPosition?(CGSize(width: position.offset, height: position.angle))
        return unsafeDowncast(made!, to: self)
    }

    @MainActor @preconcurrency public var shape: UIPointerShape {
        UIPointerShape._unconditionallyBridgeFromObjectiveC(__shape)
    }
}

extension UIPointerStyle {
    @MainActor @preconcurrency public convenience init(effect: UIPointerEffect, shape: UIPointerShape? = nil) {
        self.init(__effect: effect._bridgeToObjectiveC(), shape: shape.map { $0._bridgeToObjectiveC() })
    }

    @MainActor @preconcurrency public convenience init(shape: UIPointerShape, constrainedAxes: UIAxis = []) {
        self.init(__shape: shape._bridgeToObjectiveC(), constrainedAxes: constrainedAxes)
    }
}

extension UIPointerRegion {
    @MainActor @preconcurrency public convenience init(rect: CGRect, identifier: AnyHashable? = nil) {
        self.init(__rect: rect, identifier: identifier.map { $0.base as AnyObject as! NSObjectProtocol })
    }

    @MainActor @preconcurrency public var identifier: AnyHashable? {
        (__identifier as AnyObject?) as? AnyHashable
    }
}

private final class ProviderBox {
    let provider: UIButton.PointerStyleProvider
    init(_ provider: @escaping UIButton.PointerStyleProvider) { self.provider = provider }
}

private var providerKey: UInt8 = 0

extension UIButton {
    public typealias PointerStyleProvider = (
        _ button: UIButton, _ proposedEffect: UIPointerEffect, _ proposedShape: UIPointerShape
    ) -> UIPointerStyle?

    @MainActor @preconcurrency public var pointerStyleProvider: UIButton.PointerStyleProvider? {
        get { (objc_getAssociatedObject(self, &providerKey) as? ProviderBox)?.provider }
        set {
            objc_setAssociatedObject(
                self, &providerKey, newValue.map { ProviderBox($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            __pointerStyleProvider = newValue.map { provider in
                { button, effect, shape in
                    provider(
                        button, UIPointerEffect._unconditionallyBridgeFromObjectiveC(effect),
                        UIPointerShape._unconditionallyBridgeFromObjectiveC(shape))
                }
            }
        }
    }
}

extension UIBandSelectionInteraction {
    @MainActor @preconcurrency public var selectionRect: CGRect? {
        __selectionRect.isNull ? nil : __selectionRect
    }
}

extension UIToolTipConfiguration {
    @MainActor @preconcurrency public var sourceRect: CGRect? {
        __sourceRect.isNull ? nil : __sourceRect
    }
}

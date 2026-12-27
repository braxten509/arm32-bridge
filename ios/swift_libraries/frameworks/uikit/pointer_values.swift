// Describes the looks a mouse or trackpad pointer takes, as Swift values with an Objective-C form.
//
// Used by views and buttons that change the pointer.
// Uses the Objective-C pointer classes, made by name; each keeps the Swift value it came from.
//
// Main parts, in order: shapes, effects, and the way between each and its Objective-C form.

import Foundation
import CoreGraphics
import ObjectiveC

public enum UIPointerShape {
    case path(_: UIBezierPath)
    case roundedRect(_: CGRect, radius: CGFloat = UIPointerShape.defaultCornerRadius)
    case verticalBeam(length: CGFloat)
    case horizontalBeam(length: CGFloat)

    public static let defaultCornerRadius: CGFloat = 8
}

public enum UIPointerEffect: Sendable, Equatable {
    public enum TintMode: Sendable, Equatable {
        case none, overlay, underlay
    }

    case automatic(_: UITargetedPreview)
    case highlight(_: UITargetedPreview)
    case lift(_: UITargetedPreview)
    case hover(
        _: UITargetedPreview, preferredTintMode: UIPointerEffect.TintMode = .overlay,
        prefersShadow: Bool = false, prefersScaledContent: Bool = true
    )

    public var preview: UITargetedPreview {
        switch self {
        case .automatic(let preview), .highlight(let preview), .lift(let preview): return preview
        case .hover(let preview, _, _, _): return preview
        }
    }

    public static func == (a: UIPointerEffect, b: UIPointerEffect) -> Bool {
        switch (a, b) {
        case (.automatic(let first), .automatic(let second)), (.highlight(let first), .highlight(let second)),
            (.lift(let first), .lift(let second)):
            return first === second
        case (.hover(let first, let tint, let shadow, let scaled),
              .hover(let second, let otherTint, let otherShadow, let otherScaled)):
            return first === second && tint == otherTint && shadow == otherShadow && scaled == otherScaled
        default: return false
        }
    }
}

@objc private protocol PointerShapeMakers {
    @objc optional static func shapeWithPath(_ path: UIBezierPath) -> AnyObject
    @objc(shapeWithRoundedRect:cornerRadius:)
    optional static func roundedShape(_ rect: CGRect, cornerRadius: CGFloat) -> AnyObject
    @objc(beamWithPreferredLength:axis:)
    optional static func beamShape(_ length: CGFloat, axis: UInt) -> AnyObject
}

@objc private protocol PointerEffectMakers {
    @objc optional static func effectWithPreview(_ preview: UITargetedPreview) -> AnyObject
}

@objc private protocol PointerHoverValues {
    var preferredTintMode: Int { get set }
    var prefersShadow: Bool { get set }
    var prefersScaledContent: Bool { get set }
}

private final class PointerShapeBox {
    let shape: UIPointerShape
    init(_ shape: UIPointerShape) { self.shape = shape }
}

private final class PointerEffectBox {
    let effect: UIPointerEffect
    init(_ effect: UIPointerEffect) { self.effect = effect }
}

private var shapeKey: UInt8 = 0
private var effectKey: UInt8 = 0

extension UIPointerShape: _ObjectiveCBridgeable {
    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> __UIPointerShape {
        let type: AnyClass = NSClassFromString("UIPointerShape")!
        let made: AnyObject?
        switch self {
        case .path(let path): made = type.shapeWithPath?(path)
        case .roundedRect(let rect, let radius): made = type.roundedShape?(rect, cornerRadius: radius)
        case .verticalBeam(let length):
            made = type.beamShape?(length, axis: UInt(UIAxis.vertical.rawValue))
        case .horizontalBeam(let length):
            made = type.beamShape?(length, axis: UInt(UIAxis.horizontal.rawValue))
        }
        let shape = made!
        objc_setAssociatedObject(shape, &shapeKey, PointerShapeBox(self), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return unsafeBitCast(shape, to: __UIPointerShape.self)
    }

    public static func _forceBridgeFromObjectiveC(_ input: __UIPointerShape, result: inout UIPointerShape?) {
        precondition(_conditionallyBridgeFromObjectiveC(input, result: &result))
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ input: __UIPointerShape, result: inout UIPointerShape?
    ) -> Bool {
        result = (objc_getAssociatedObject(input, &shapeKey) as? PointerShapeBox)?.shape
        return result != nil
    }

    @_effects(readonly) public static func _unconditionallyBridgeFromObjectiveC(
        _ _effect: __UIPointerShape?
    ) -> UIPointerShape {
        var result: UIPointerShape?
        if let shape = _effect { _ = _conditionallyBridgeFromObjectiveC(shape, result: &result) }
        return result ?? .roundedRect(.zero)
    }
}

extension UIPointerEffect: _ObjectiveCBridgeable {
    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> __UIPointerEffect {
        let name: String
        switch self {
        case .automatic: name = "UIPointerEffect"
        case .highlight: name = "UIPointerHighlightEffect"
        case .lift: name = "UIPointerLiftEffect"
        case .hover: name = "UIPointerHoverEffect"
        }
        let type: AnyClass = NSClassFromString(name)!
        let made: AnyObject = type.effectWithPreview!(preview)
        if case .hover(_, let tint, let shadow, let scaled) = self {
            let values = unsafeBitCast(made, to: PointerHoverValues.self)
            switch tint {
            case .none: values.preferredTintMode = 0
            case .overlay: values.preferredTintMode = 1
            case .underlay: values.preferredTintMode = 2
            }
            values.prefersShadow = shadow
            values.prefersScaledContent = scaled
        }
        objc_setAssociatedObject(made, &effectKey, PointerEffectBox(self), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return unsafeBitCast(made, to: __UIPointerEffect.self)
    }

    public static func _forceBridgeFromObjectiveC(_ input: __UIPointerEffect, result: inout UIPointerEffect?) {
        precondition(_conditionallyBridgeFromObjectiveC(input, result: &result))
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ input: __UIPointerEffect, result: inout UIPointerEffect?
    ) -> Bool {
        result = (objc_getAssociatedObject(input, &effectKey) as? PointerEffectBox)?.effect
        return result != nil
    }

    @_effects(readonly) public static func _unconditionallyBridgeFromObjectiveC(
        _ internalEffect: __UIPointerEffect?
    ) -> UIPointerEffect {
        var result: UIPointerEffect?
        _forceBridgeFromObjectiveC(internalEffect!, result: &result)
        return result!
    }
}

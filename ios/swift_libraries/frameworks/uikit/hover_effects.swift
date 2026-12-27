// Says how a view looks while a pointer rests on it.
//
// Used by views that set a hover style.
// Uses the Objective-C hover classes, made by name, and the style's refined maker.
//
// Main parts, in order: the protocol, the four effects, and the hover style.

import Foundation
import ObjectiveC

public protocol UIHoverEffect {
    func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect
    func _makeBridgedEffect() -> any __UIHoverEffect
}

public struct _UIHoverEffectResolutionContext {}

public struct _UIResolvedHoverEffect: UIHoverEffect {
    let bridged: any __UIHoverEffect

    public func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect { self }
    public func _makeBridgedEffect() -> any __UIHoverEffect { bridged }
}

private func namedHoverEffect(_ name: String) -> any __UIHoverEffect {
    let type = NSClassFromString(name) as! NSObject.Type
    return unsafeBitCast(type.init(), to: (any __UIHoverEffect).self)
}

public struct UIHoverHighlightEffect: UIHoverEffect {
    public init() {}

    public func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect {
        _UIResolvedHoverEffect(bridged: _makeBridgedEffect())
    }

    public func _makeBridgedEffect() -> any __UIHoverEffect { namedHoverEffect("UIHoverHighlightEffect") }
}

extension UIHoverEffect where Self == UIHoverHighlightEffect {
    public static var highlight: UIHoverHighlightEffect { UIHoverHighlightEffect() }
}

public struct UIHoverLiftEffect: UIHoverEffect {
    public init() {}

    public func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect {
        _UIResolvedHoverEffect(bridged: _makeBridgedEffect())
    }

    public func _makeBridgedEffect() -> any __UIHoverEffect { namedHoverEffect("UIHoverLiftEffect") }
}

extension UIHoverEffect where Self == UIHoverLiftEffect {
    public static var lift: UIHoverLiftEffect { UIHoverLiftEffect() }
}

public struct UIHoverAutomaticEffect: UIHoverEffect {
    public init() {}

    public func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect {
        _UIResolvedHoverEffect(bridged: _makeBridgedEffect())
    }

    public func _makeBridgedEffect() -> any __UIHoverEffect { namedHoverEffect("UIHoverAutomaticEffect") }
}

extension UIHoverEffect where Self == UIHoverAutomaticEffect {
    public static var automatic: UIHoverAutomaticEffect { UIHoverAutomaticEffect() }
}

extension UIPointerEffect: UIHoverEffect {
    public func _resolve(in context: _UIHoverEffectResolutionContext) -> _UIResolvedHoverEffect {
        _UIResolvedHoverEffect(bridged: _makeBridgedEffect())
    }

    public func _makeBridgedEffect() -> any __UIHoverEffect {
        unsafeBitCast(_bridgeToObjectiveC(), to: (any __UIHoverEffect).self)
    }
}

private final class HoverChoice {
    var effect: any UIHoverEffect
    var shape: UIShape?

    init(effect: any UIHoverEffect, shape: UIShape?) {
        self.effect = effect
        self.shape = shape
    }
}

private var hoverKey: UInt8 = 0

extension UIHoverStyle {
    private var choice: HoverChoice {
        if let choice = objc_getAssociatedObject(self, &hoverKey) as? HoverChoice { return choice }
        let choice = HoverChoice(effect: UIHoverAutomaticEffect(), shape: nil)
        objc_setAssociatedObject(self, &hoverKey, choice, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return choice
    }

    @MainActor @preconcurrency public var effect: any UIHoverEffect {
        get { choice.effect }
        set {
            choice.effect = newValue
            let selector = Selector(("_setHoverEffect:"))
            if responds(to: selector) { _ = perform(selector, with: newValue._makeBridgedEffect()) }
        }
    }

    @MainActor @preconcurrency public var shape: UIShape? {
        get { choice.shape }
        set { choice.shape = newValue }
    }

    @MainActor @preconcurrency public convenience init(effect: some UIHoverEffect, shape: UIShape? = nil) {
        self.init(__effect: effect._makeBridgedEffect(), shape: nil)
        choice.effect = effect
        choice.shape = shape
    }

    @MainActor @preconcurrency public convenience init(shape: UIShape? = nil) {
        self.init(effect: UIHoverAutomaticEffect(), shape: shape)
    }
}

extension UIHoverStyle: @unchecked Sendable {}

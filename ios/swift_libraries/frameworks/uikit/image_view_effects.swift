// Lets image views move their symbols, and keeps how a symbol turns into another.
//
// Used by programs that move symbols and by button configurations.
// Uses the effect objects and the image view's Objective-C calls, named here by their selectors.
//
// Main parts, in order: the calls, what a finished effect says, the image view, and the transition.

import Foundation
import ObjectiveC
@_spi(GameBridge) import Symbols

@objc private protocol SymbolImageMoving {
    @objc(addSymbolEffect:options:animated:completion:)
    func addEffect(
        _ effect: NSObject, options: NSObject, animated: Bool,
        completion: (@convention(block) (NSObject) -> Void)?)
    @objc(removeSymbolEffectOfType:options:animated:completion:)
    func removeEffect(
        _ effect: NSObject, options: NSObject, animated: Bool,
        completion: (@convention(block) (NSObject) -> Void)?)
    @objc(removeAllSymbolEffectsWithOptions:animated:)
    func removeEffects(options: NSObject, animated: Bool)
    @objc(setSymbolImage:withContentTransition:options:completion:)
    func setSymbol(
        _ image: UIImage, transition: NSObject, options: NSObject,
        completion: (@convention(block) (NSObject) -> Void)?)
}

@objc private protocol SymbolCompletionValues {
    var isFinished: Bool { get }
    var sender: AnyObject? { get }
}

public typealias UISymbolEffectCompletion = (UISymbolEffectCompletionContext) -> Void

@MainActor @preconcurrency public struct UISymbolEffectCompletionContext {
    public let isFinished: Bool
    public private(set) weak var sender: AnyObject?
    public let effect: any Symbols.SymbolEffect
}

extension UISymbolEffectCompletionContext: Sendable {}

@MainActor private func report(
    _ completion: UISymbolEffectCompletion?, effect: any SymbolEffect
) -> (@convention(block) (NSObject) -> Void)? {
    guard let completion else { return nil }
    return { context in
        let values = unsafeBitCast(context, to: SymbolCompletionValues.self)
        completion(UISymbolEffectCompletionContext(
            isFinished: values.isFinished, sender: values.sender, effect: effect))
    }
}

extension UIImageView {
    private var moving: SymbolImageMoving { unsafeBitCast(self, to: SymbolImageMoving.self) }

    private func add(
        _ effect: any SymbolEffect, _ options: SymbolEffectOptions, _ animated: Bool,
        _ completion: UISymbolEffectCompletion?
    ) {
        moving.addEffect(
            symbolMovement(effect.configuration.look), options: symbolMovementOptions(options),
            animated: animated, completion: report(completion, effect: effect))
    }

    private func remove(
        _ effect: any SymbolEffect, _ options: SymbolEffectOptions, _ animated: Bool,
        _ completion: UISymbolEffectCompletion?
    ) {
        moving.removeEffect(
            symbolMovement(effect.configuration.look), options: symbolMovementOptions(options),
            animated: animated, completion: report(completion, effect: effect))
    }

    public func addSymbolEffect(
        _ effect: some Symbols.SymbolEffect & Symbols.DiscreteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        add(effect, options, animated, completion)
    }

    public func addSymbolEffect(
        _ effect: some Symbols.SymbolEffect & Symbols.IndefiniteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        add(effect, options, animated, completion)
    }

    public func addSymbolEffect(
        _ effect: some Symbols.SymbolEffect & Symbols.DiscreteSymbolEffect & Symbols.IndefiniteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        add(effect, options, animated, completion)
    }

    public func removeSymbolEffect(
        ofType effect: some Symbols.SymbolEffect & Symbols.DiscreteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        remove(effect, options, animated, completion)
    }

    public func removeSymbolEffect(
        ofType effect: some Symbols.SymbolEffect & Symbols.IndefiniteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        remove(effect, options, animated, completion)
    }

    public func removeSymbolEffect(
        ofType effect: some Symbols.SymbolEffect & Symbols.DiscreteSymbolEffect & Symbols.IndefiniteSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, animated: Bool = true,
        completion: UISymbolEffectCompletion? = nil
    ) {
        remove(effect, options, animated, completion)
    }

    public func removeAllSymbolEffects(options: Symbols.SymbolEffectOptions = .default, animated: Bool = true) {
        moving.removeEffects(options: symbolMovementOptions(options), animated: animated)
    }

    public func setSymbolImage(
        _ image: UIImage, contentTransition: some Symbols.SymbolEffect & Symbols.ContentTransitionSymbolEffect,
        options: Symbols.SymbolEffectOptions = .default, completion: UISymbolEffectCompletion? = nil
    ) {
        moving.setSymbol(
            image, transition: symbolMovement(contentTransition.configuration.look),
            options: symbolMovementOptions(options), completion: report(completion, effect: contentTransition))
    }
}

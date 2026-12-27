// Turns Swift symbol effects and their options into the Objective-C objects that move symbols.
//
// Used by image views, bar items, and symbol content transitions.
// Uses `Symbols`' own description of an effect, and the Objective-C effect classes by name.
//
// Main parts, in order: the maker calls, the effect, the content transition, and the options.

import Foundation
@_spi(GameBridge) import Symbols

@objc private protocol SymbolMovementMakers {
    @objc(wiggleCustomAngleEffect:) optional static func makeWiggleCustomAngleEffect(_ degrees: Double) -> AnyObject
    @objc optional static func behaviorPeriodicWithCount(_ count: Int, delay: Double) -> AnyObject
    @objc(behaviorPeriodicWithCount:) optional static func behavior(count: Int) -> AnyObject
    @objc(behaviorPeriodicWithDelay:) optional static func behavior(delay: Double) -> AnyObject
    @objc optional static func optionsWithSpeed(_ speed: Double) -> AnyObject
}

@objc private protocol SymbolOptionChanges {
    @objc optional func optionsWithSpeed(_ speed: Double) -> AnyObject
}

private func object(_ className: String, _ maker: String, with argument: Any? = nil) -> NSObject {
    let type: AnyObject = NSClassFromString(className)!
    let selector = Selector((maker))
    let made = argument == nil ? type.perform(selector) : type.perform(selector, with: argument)
    return made!.takeUnretainedValue() as! NSObject
}

private func changed(_ movement: NSObject, _ call: String, with argument: Any? = nil) -> NSObject {
    let selector = Selector((call))
    guard movement.responds(to: selector) else { return movement }
    let made = argument == nil ? movement.perform(selector) : movement.perform(selector, with: argument)
    return made?.takeUnretainedValue() as? NSObject ?? movement
}

private func makerWord(_ motion: SymbolLook.Motion) -> String {
    switch motion {
    case .usual, .angle: return ""
    case .up: return "Up"
    case .down: return "Down"
    case .left: return "Left"
    case .right: return "Right"
    case .forward: return "Forward"
    case .backward: return "Backward"
    case .clockwise: return "Clockwise"
    case .counterClockwise: return "CounterClockwise"
    case .downUp: return "DownUp"
    case .upUp: return "UpUp"
    case .offUp: return "OffUp"
    case .plain: return "Plain"
    case .pulse: return "Pulse"
    }
}

private func className(_ kind: SymbolLook.Kind) -> (name: String, prefix: String, ending: String) {
    let effects: [SymbolLook.Kind: String] = [
        .pulse: "Pulse", .bounce: "Bounce", .variableColor: "VariableColor", .scale: "Scale",
        .appear: "Appear", .disappear: "Disappear", .wiggle: "Wiggle", .rotate: "Rotate",
        .breathe: "Breathe", .drawOn: "DrawOn", .drawOff: "DrawOff"
    ]
    if let word = effects[kind] {
        return ("NSSymbol\(word)Effect", word.prefix(1).lowercased() + word.dropFirst(), "Effect")
    }
    switch kind {
    case .replace: return ("NSSymbolReplaceContentTransition", "replace", "Transition")
    case .magicReplace: return ("NSSymbolMagicReplaceContentTransition", "magic", "Transition")
    default: return ("NSSymbolAutomaticContentTransition", "", "Transition")
    }
}

/// The Objective-C effect or content transition that does what `look` describes.
func symbolMovement(_ look: SymbolLook) -> NSObject {
    let names = className(look.kind)
    let plain = names.ending == "Effect" ? "effect" : "transition"
    var movement: NSObject
    switch (look.kind, look.motion) {
    case (.magicReplace, _):
        let fallback = object("NSSymbolReplaceContentTransition", "transition")
        movement = object(names.name, "magicTransitionWithFallback:", with: fallback)
    case (.wiggle, .angle(let degrees)):
        let type: AnyClass = NSClassFromString(names.name)!
        movement = type.makeWiggleCustomAngleEffect!(degrees) as! NSObject
    case (_, .usual):
        movement = object(names.name, plain)
    default:
        movement = object(names.name, names.prefix + makerWord(look.motion) + names.ending)
    }
    let start = names.ending == "Effect" ? "effectWith" : "transitionWith"
    switch look.scope {
    case .usual: break
    case .byLayer: movement = changed(movement, start + "ByLayer")
    case .wholeSymbol: movement = changed(movement, start + "WholeSymbol")
    case .individually: movement = changed(movement, start + "Individually")
    }
    if let reversing = look.isReversing {
        movement = changed(movement, reversing ? "effectWithReversing" : "effectWithNonReversing")
    }
    if let cumulative = look.isCumulative {
        movement = changed(movement, cumulative ? "effectWithCumulative" : "effectWithIterative")
    }
    if let hides = look.hidesInactiveLayers {
        movement = changed(movement, hides ? "effectWithHideInactiveLayers" : "effectWithDimInactiveLayers")
    }
    return movement
}

private func repeatBehavior(count: Int?, delay: Double?) -> AnyObject {
    let type: AnyClass = NSClassFromString("NSSymbolEffectOptionsRepeatBehavior")!
    if let count, let delay { return type.behaviorPeriodicWithCount!(count, delay: delay) }
    if let count { return type.behavior!(count: count) }
    if let delay { return type.behavior!(delay: delay) }
    return object("NSSymbolEffectOptionsRepeatBehavior", "behaviorPeriodic")
}

func symbolMovementOptions(_ options: SymbolEffectOptions) -> NSObject {
    var made = object("NSSymbolEffectOptions", "options")
    switch options.repetitionOfEffect {
    case .usual: break
    case .once: made = changed(made, "optionsWithNonRepeating")
    case .continuous:
        let behavior = object("NSSymbolEffectOptionsRepeatBehavior", "behaviorContinuous")
        made = changed(made, "optionsWithRepeatBehavior:", with: behavior)
    case .periodic(let count, let delay):
        let behavior = repeatBehavior(count: count, delay: delay)
        made = changed(made, "optionsWithRepeatBehavior:", with: behavior)
    }
    if options.speedOfEffect != 1 {
        let values: AnyObject = made
        made = values.optionsWithSpeed?(options.speedOfEffect) as? NSObject ?? made
    }
    return made
}

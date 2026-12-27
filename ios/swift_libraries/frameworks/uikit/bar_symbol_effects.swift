// Turns Swift symbol effects and their options into the objects UIKit's Objective-C side animates.
//
// Used by bar button items and symbol content transitions.
// Uses our Symbols library's description of each effect and the Objective-C makers.
//
// Main parts, in order: the effect's class and maker, its marks, then the options.

import Foundation
import ObjectiveC
@_spi(GameBridge) import Symbols

func barSymbolEffect(_ effect: some SymbolEffect) -> NSObject {
    let look = effect.configuration.look
    let made: NSObject
    var verb = "effect"
    switch look.kind {
    case .pulse: made = callMaker("NSSymbolPulseEffect", "effect")
    case .bounce: made = callMaker("NSSymbolBounceEffect", directed("bounce", look.motion, "Effect"))
    case .variableColor: made = callMaker("NSSymbolVariableColorEffect", "effect")
    case .scale: made = callMaker("NSSymbolScaleEffect", directed("scale", look.motion, "Effect"))
    case .appear: made = callMaker("NSSymbolAppearEffect", directed("appear", look.motion, "Effect"))
    case .disappear: made = callMaker("NSSymbolDisappearEffect", directed("disappear", look.motion, "Effect"))
    case .wiggle:
        if case .angle(let degrees) = look.motion {
            let (objectClass, selector, code) = nativeMaker("NSSymbolWiggleEffect", "wiggleCustomAngleEffect:")
            typealias Call = @convention(c) (AnyClass, Selector, Double) -> Unmanaged<NSObject>
            made = unsafeBitCast(code, to: Call.self)(objectClass, selector, degrees).takeUnretainedValue()
        } else {
            made = callMaker("NSSymbolWiggleEffect", directed("wiggle", look.motion, "Effect"))
        }
    case .rotate: made = callMaker("NSSymbolRotateEffect", directed("rotate", look.motion, "Effect"))
    case .breathe: made = callMaker("NSSymbolBreatheEffect", directed("breathe", look.motion, "Effect"))
    case .drawOn: made = callMaker("NSSymbolDrawOnEffect", "effect")
    case .drawOff: made = callMaker("NSSymbolDrawOffEffect", "effect")
    case .automatic:
        verb = "transition"
        made = callMaker("NSSymbolAutomaticContentTransition", "transition")
    case .replace:
        verb = "transition"
        made = callMaker("NSSymbolReplaceContentTransition", directed("replace", look.motion, "Transition"))
    case .magicReplace:
        verb = "transition"
        let fallback = callMaker("NSSymbolReplaceContentTransition", "transition")
        let (objectClass, selector, code) = nativeMaker(
            "NSSymbolReplaceContentTransition", "magicTransitionWithFallback:")
        typealias Call = @convention(c) (AnyClass, Selector, NSObject) -> Unmanaged<NSObject>
        made = unsafeBitCast(code, to: Call.self)(objectClass, selector, fallback).takeUnretainedValue()
    }
    var marks: [String] = []
    switch look.scope {
    case .usual: break
    case .byLayer: marks.append("ByLayer")
    case .wholeSymbol: marks.append("WholeSymbol")
    case .individually: marks.append("Individually")
    }
    if let cumulative = look.isCumulative { marks.append(cumulative ? "Cumulative" : "Iterative") }
    if let reversing = look.isReversing { marks.append(reversing ? "Reversing" : "NonReversing") }
    if let hides = look.hidesInactiveLayers { marks.append(hides ? "HideInactiveLayers" : "DimInactiveLayers") }
    return marks.reduce(made) { marked, mark in
        let selector = NSSelectorFromString(verb + "With" + mark)
        guard marked.responds(to: selector) else { return marked }
        return marked.perform(selector)?.takeUnretainedValue() as? NSObject ?? marked
    }
}

private func directed(_ kind: String, _ motion: SymbolLook.Motion, _ ending: String) -> String {
    let way: String
    switch motion {
    case .up: way = "Up"
    case .down: way = "Down"
    case .left: way = "Left"
    case .right: way = "Right"
    case .forward: way = "Forward"
    case .backward: way = "Backward"
    case .clockwise: way = "Clockwise"
    case .counterClockwise: way = "CounterClockwise"
    case .downUp: way = "DownUp"
    case .upUp: way = "UpUp"
    case .offUp: way = "OffUp"
    case .plain: way = "Plain"
    case .pulse: way = "Pulse"
    case .usual, .angle: return ending.lowercased()
    }
    return kind + way + ending
}

func barSymbolOptions(_ options: SymbolEffectOptions) -> NSObject {
    var made = callMaker("NSSymbolEffectOptions", "options")
    if options.speedOfEffect != 1 {
        let selector = NSSelectorFromString("optionsWithSpeed:")
        if made.responds(to: selector), let code = made.method(for: selector) {
            typealias Call = @convention(c) (AnyObject, Selector, Double) -> Unmanaged<NSObject>
            made = unsafeBitCast(code, to: Call.self)(made, selector, options.speedOfEffect).takeUnretainedValue()
        }
    }
    let repeated: String?
    switch options.repetitionOfEffect {
    case .usual: repeated = nil
    case .once: repeated = "optionsWithNonRepeating"
    case .periodic(let count, _):
        if let count {
            let selector = NSSelectorFromString("optionsWithRepeatCount:")
            if made.responds(to: selector), let code = made.method(for: selector) {
                typealias Call = @convention(c) (AnyObject, Selector, Int) -> Unmanaged<NSObject>
                made = unsafeBitCast(code, to: Call.self)(made, selector, count).takeUnretainedValue()
            }
            repeated = nil
        } else {
            repeated = "optionsWithRepeating"
        }
    case .continuous: repeated = "optionsWithRepeating"
    }
    if let repeated {
        made = made.perform(NSSelectorFromString(repeated))?.takeUnretainedValue() as? NSObject ?? made
    }
    return made
}

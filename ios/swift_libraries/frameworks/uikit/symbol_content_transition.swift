// A button's way of changing from one symbol to another.
//
// Used by button configurations.
// Uses UIKit's Objective-C transition object and the symbol effect objects.
//
// Main parts, in order: what is kept, then the maker and its two values.

import Foundation
import ObjectiveC
import Symbols

private var transitionKey: UInt8 = 0
private var optionsKey: UInt8 = 0

// The wanted type is the initializer's own, so it need not be named here.
private func typed<Wanted: AnyObject>(_ object: NSObject) -> Wanted {
    unsafeDowncast(object, to: Wanted.self)
}

extension UISymbolContentTransition {
    public var contentTransition: any ContentTransitionSymbolEffect & SymbolEffect {
        associatedValue(self, &transitionKey) ?? AutomaticSymbolEffect.automatic
    }

    public var options: SymbolEffectOptions { associatedValue(self, &optionsKey) ?? .default }

    public convenience init(
        _ contentTransition: any ContentTransitionSymbolEffect & SymbolEffect,
        options: SymbolEffectOptions = .default
    ) {
        self.init(
            __contentTransition: typed(barSymbolEffect(contentTransition)),
            options: typed(barSymbolOptions(options)))
        associate(contentTransition, with: self, &transitionKey)
        associate(options, with: self, &optionsKey)
    }
}

// Effects that change how strongly a symbol shows.
//
// Used by games and by our SwiftUI and UIKit.
// Uses `SymbolLook`.
//
// Main parts, in order: pulse, colors running through the layers, and the usual effect.

extension SymbolEffect where Self == PulseSymbolEffect {
    @_alwaysEmitIntoClient public static var pulse: PulseSymbolEffect { PulseSymbolEffect() }
}

/// Fades a symbol in and out.
public struct PulseSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.pulse)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var byLayer: PulseSymbolEffect { PulseSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: PulseSymbolEffect { PulseSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == VariableColorSymbolEffect {
    @_alwaysEmitIntoClient public static var variableColor: VariableColorSymbolEffect { VariableColorSymbolEffect() }
}

/// Lights the layers of a symbol one after another.
public struct VariableColorSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.variableColor)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var reversing: VariableColorSymbolEffect { VariableColorSymbolEffect(look.setting(\.isReversing, true)) }
    public var nonReversing: VariableColorSymbolEffect { VariableColorSymbolEffect(look.setting(\.isReversing, false)) }
    public var cumulative: VariableColorSymbolEffect { VariableColorSymbolEffect(look.setting(\.isCumulative, true)) }
    public var iterative: VariableColorSymbolEffect { VariableColorSymbolEffect(look.setting(\.isCumulative, false)) }
    public var hideInactiveLayers: VariableColorSymbolEffect {
        VariableColorSymbolEffect(look.setting(\.hidesInactiveLayers, true))
    }
    public var dimInactiveLayers: VariableColorSymbolEffect {
        VariableColorSymbolEffect(look.setting(\.hidesInactiveLayers, false))
    }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == AutomaticSymbolEffect {
    @_alwaysEmitIntoClient public static var automatic: AutomaticSymbolEffect { AutomaticSymbolEffect() }
}

/// The effect that fits best.
public struct AutomaticSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.automatic)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

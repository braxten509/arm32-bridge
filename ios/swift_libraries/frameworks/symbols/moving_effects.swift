// Effects that move or grow a symbol.
//
// Used by games and by our SwiftUI and UIKit.
// Uses `SymbolLook`.
//
// Main parts, in order: bounce, scale, wiggle, rotate and breathe.

extension SymbolEffect where Self == BounceSymbolEffect {
    @_alwaysEmitIntoClient public static var bounce: BounceSymbolEffect { BounceSymbolEffect() }
}

/// Makes a symbol hop.
public struct BounceSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.bounce)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var up: BounceSymbolEffect { BounceSymbolEffect(look.moving(.up)) }
    public var down: BounceSymbolEffect { BounceSymbolEffect(look.moving(.down)) }
    public var byLayer: BounceSymbolEffect { BounceSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: BounceSymbolEffect { BounceSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == ScaleSymbolEffect {
    @_alwaysEmitIntoClient public static var scale: ScaleSymbolEffect { ScaleSymbolEffect() }
}

/// Makes a symbol larger or smaller while it is on.
public struct ScaleSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.scale)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var up: ScaleSymbolEffect { ScaleSymbolEffect(look.moving(.up)) }
    public var down: ScaleSymbolEffect { ScaleSymbolEffect(look.moving(.down)) }
    public var byLayer: ScaleSymbolEffect { ScaleSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: ScaleSymbolEffect { ScaleSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == WiggleSymbolEffect {
    @_alwaysEmitIntoClient public static var wiggle: WiggleSymbolEffect { WiggleSymbolEffect() }
}

/// Moves a symbol to and fro.
public struct WiggleSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.wiggle)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var clockwise: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.clockwise)) }
    public var counterClockwise: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.counterClockwise)) }
    public var left: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.left)) }
    public var right: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.right)) }
    public var up: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.up)) }
    public var down: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.down)) }
    public var forward: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.forward)) }
    public var backward: WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.backward)) }
    public var byLayer: WiggleSymbolEffect { WiggleSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: WiggleSymbolEffect { WiggleSymbolEffect(look.over(.wholeSymbol)) }
    public func custom(angle: Double) -> WiggleSymbolEffect { WiggleSymbolEffect(look.moving(.angle(angle))) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == RotateSymbolEffect {
    @_alwaysEmitIntoClient public static var rotate: RotateSymbolEffect { RotateSymbolEffect() }
}

/// Turns the parts of a symbol that can turn.
public struct RotateSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.rotate)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var clockwise: RotateSymbolEffect { RotateSymbolEffect(look.moving(.clockwise)) }
    public var counterClockwise: RotateSymbolEffect { RotateSymbolEffect(look.moving(.counterClockwise)) }
    public var byLayer: RotateSymbolEffect { RotateSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: RotateSymbolEffect { RotateSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == BreatheSymbolEffect {
    @_alwaysEmitIntoClient public static var breathe: BreatheSymbolEffect { BreatheSymbolEffect() }
}

/// Makes a symbol slowly larger and smaller.
public struct BreatheSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.breathe)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var pulse: BreatheSymbolEffect { BreatheSymbolEffect(look.moving(.pulse)) }
    public var plain: BreatheSymbolEffect { BreatheSymbolEffect(look.moving(.plain)) }
    public var byLayer: BreatheSymbolEffect { BreatheSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: BreatheSymbolEffect { BreatheSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

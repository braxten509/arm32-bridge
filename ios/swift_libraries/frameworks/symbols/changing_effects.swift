// Effects for a symbol that comes, goes, or becomes another one.
//
// Used by games and by our SwiftUI and UIKit.
// Uses `SymbolLook`.
//
// Main parts, in order: appear, disappear, drawn on and off, and replace with its magic form.

extension SymbolEffect where Self == AppearSymbolEffect {
    @_alwaysEmitIntoClient public static var appear: AppearSymbolEffect { AppearSymbolEffect() }
}

/// Brings a symbol in.
public struct AppearSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.appear)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var up: AppearSymbolEffect { AppearSymbolEffect(look.moving(.up)) }
    public var down: AppearSymbolEffect { AppearSymbolEffect(look.moving(.down)) }
    public var byLayer: AppearSymbolEffect { AppearSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: AppearSymbolEffect { AppearSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == DisappearSymbolEffect {
    @_alwaysEmitIntoClient public static var disappear: DisappearSymbolEffect { DisappearSymbolEffect() }
}

/// Takes a symbol away.
public struct DisappearSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.disappear)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var up: DisappearSymbolEffect { DisappearSymbolEffect(look.moving(.up)) }
    public var down: DisappearSymbolEffect { DisappearSymbolEffect(look.moving(.down)) }
    public var byLayer: DisappearSymbolEffect { DisappearSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: DisappearSymbolEffect { DisappearSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == DrawOnSymbolEffect {
    @_alwaysEmitIntoClient public static var drawOn: DrawOnSymbolEffect { DrawOnSymbolEffect() }
}

/// Draws a symbol along its lines.
public struct DrawOnSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.drawOn)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var byLayer: DrawOnSymbolEffect { DrawOnSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: DrawOnSymbolEffect { DrawOnSymbolEffect(look.over(.wholeSymbol)) }
    public var individually: DrawOnSymbolEffect { DrawOnSymbolEffect(look.over(.individually)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == DrawOffSymbolEffect {
    @_alwaysEmitIntoClient public static var drawOff: DrawOffSymbolEffect { DrawOffSymbolEffect() }
}

/// Takes a symbol away along its lines.
public struct DrawOffSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.drawOff)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var byLayer: DrawOffSymbolEffect { DrawOffSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: DrawOffSymbolEffect { DrawOffSymbolEffect(look.over(.wholeSymbol)) }
    public var individually: DrawOffSymbolEffect { DrawOffSymbolEffect(look.over(.individually)) }
    public var reversed: DrawOffSymbolEffect { DrawOffSymbolEffect(look.setting(\.isReversing, true)) }
    public var nonReversed: DrawOffSymbolEffect { DrawOffSymbolEffect(look.setting(\.isReversing, false)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension SymbolEffect where Self == ReplaceSymbolEffect {
    @_alwaysEmitIntoClient public static var replace: ReplaceSymbolEffect { ReplaceSymbolEffect() }
}

/// Puts another symbol in the place of this one.
public struct ReplaceSymbolEffect: SymbolEffect {
    private var look = SymbolLook(.replace)

    @usableFromInline init() {}

    private init(_ look: SymbolLook) { self.look = look }

    public var downUp: ReplaceSymbolEffect { ReplaceSymbolEffect(look.moving(.downUp)) }
    public var upUp: ReplaceSymbolEffect { ReplaceSymbolEffect(look.moving(.upUp)) }
    public var offUp: ReplaceSymbolEffect { ReplaceSymbolEffect(look.moving(.offUp)) }
    public var byLayer: ReplaceSymbolEffect { ReplaceSymbolEffect(look.over(.byLayer)) }
    public var wholeSymbol: ReplaceSymbolEffect { ReplaceSymbolEffect(look.over(.wholeSymbol)) }
    public var configuration: SymbolEffectConfiguration { SymbolEffectConfiguration(look) }
}

extension ReplaceSymbolEffect {
    /// Moves the parts two symbols share, and does `fallback` for symbols that share none.
    public struct MagicReplace: SymbolEffect {
        let fallback: SymbolLook

        public var configuration: SymbolEffectConfiguration {
            SymbolEffectConfiguration(fallback.setting(\.kind, .magicReplace))
        }
    }

    public func magic(fallback: ReplaceSymbolEffect) -> MagicReplace {
        MagicReplace(fallback: fallback.configuration.look)
    }

    public static var downUp: ReplaceSymbolEffect { ReplaceSymbolEffect().downUp }
    public static var upUp: ReplaceSymbolEffect { ReplaceSymbolEffect().upUp }
    public static var offUp: ReplaceSymbolEffect { ReplaceSymbolEffect().offUp }
}

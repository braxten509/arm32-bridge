// Chooses how a palette draws its selected option.
//
// Used by palette pickers and their option views.
// Uses symbol variants and the picker environment.
//
// Main parts, in order: palette settings and the view modifier.

public struct PaletteSelectionEffect: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case automatic
        case custom
        case symbolVariant(SymbolVariants)
    }

    let kind: Kind

    public static func == (first: Self, second: Self) -> Bool { return first.kind == second.kind }

    public static let automatic = Self(kind: .automatic)
    public static let custom = Self(kind: .custom)

    public static func symbolVariant(_ variant: SymbolVariants) -> Self {
        return Self(kind: .symbolVariant(variant))
    }
}

struct PaletteEffectKey: EnvironmentKey { static let defaultValue = PaletteSelectionEffect.automatic }

extension View {
    nonisolated public func paletteSelectionEffect(_ effect: PaletteSelectionEffect) -> some View {
        return environment(\.[setting: SettingKind<PaletteEffectKey>()], effect)
    }
}

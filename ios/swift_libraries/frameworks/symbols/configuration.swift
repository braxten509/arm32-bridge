// The protocols every symbol effect belongs to, and the value that says what one does.
//
// Used by all effects of this library, by our SwiftUI and UIKit, and by games.
// Uses `SymbolLook`.
//
// Main parts, in order: the effect, its configuration, and what an effect may be used for.

@_exported import Symbols

public protocol SymbolEffect: Hashable, Sendable {
    var configuration: SymbolEffectConfiguration { get }
}

public struct SymbolEffectConfiguration: Hashable, Sendable {
    @_spi(GameBridge) public let look: SymbolLook

    init(_ look: SymbolLook) { self.look = look }
}

/// Moves a symbol while it comes or goes.
@_marker public protocol TransitionSymbolEffect {}
/// Moves one symbol into another.
@_marker public protocol ContentTransitionSymbolEffect {}
/// Goes on until it is taken away.
@_marker public protocol IndefiniteSymbolEffect {}
/// Runs once for each change of a value.
@_marker public protocol DiscreteSymbolEffect {}

extension AppearSymbolEffect: TransitionSymbolEffect, IndefiniteSymbolEffect {}
extension DisappearSymbolEffect: TransitionSymbolEffect, IndefiniteSymbolEffect {}
extension AutomaticSymbolEffect: TransitionSymbolEffect, ContentTransitionSymbolEffect {}
extension DrawOnSymbolEffect: TransitionSymbolEffect, IndefiniteSymbolEffect {}
extension DrawOffSymbolEffect: TransitionSymbolEffect, IndefiniteSymbolEffect {}
extension ReplaceSymbolEffect: ContentTransitionSymbolEffect {}
extension ReplaceSymbolEffect.MagicReplace: ContentTransitionSymbolEffect {}
extension PulseSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}
extension VariableColorSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}
extension ScaleSymbolEffect: IndefiniteSymbolEffect {}
extension WiggleSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}
extension RotateSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}
extension BreatheSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}
extension BounceSymbolEffect: IndefiniteSymbolEffect, DiscreteSymbolEffect {}

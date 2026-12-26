// How fast and how often a symbol effect runs.
//
// Used by games and by our SwiftUI and UIKit.
// Uses nothing else.
//
// Main parts, in order: the options, the ways to repeat, and what our own libraries read.

public struct SymbolEffectOptions: Hashable, Sendable {
    var speedFactor = 1.0
    var repetition = Repetition.usual

    /// How often an effect runs: as it does by itself, once, or again and again.
    @_spi(GameBridge) public enum Repetition: Hashable, Sendable {
        case usual, once
        case periodic(count: Int?, delay: Double?)
        case continuous
    }

    public static var `default`: SymbolEffectOptions { SymbolEffectOptions() }

    public static func speed(_ speed: Double) -> SymbolEffectOptions { SymbolEffectOptions().speed(speed) }

    public func speed(_ speed: Double) -> SymbolEffectOptions {
        var changed = self
        changed.speedFactor = speed
        return changed
    }

    public static func `repeat`(_ count: Int?) -> SymbolEffectOptions { SymbolEffectOptions().repeat(count) }

    public func `repeat`(_ count: Int?) -> SymbolEffectOptions { with(.periodic(count: count, delay: nil)) }

    public static var repeating: SymbolEffectOptions { SymbolEffectOptions().repeating }
    public var repeating: SymbolEffectOptions { with(.periodic(count: nil, delay: nil)) }

    public static var nonRepeating: SymbolEffectOptions { SymbolEffectOptions().nonRepeating }
    public var nonRepeating: SymbolEffectOptions { with(.once) }

    private func with(_ repetition: Repetition) -> SymbolEffectOptions {
        var changed = self
        changed.repetition = repetition
        return changed
    }
}

extension SymbolEffectOptions {
    public struct RepeatBehavior: Sendable {
        let repetition: Repetition

        public static var periodic: RepeatBehavior { periodic() }

        public static func periodic(_ count: Int? = nil, delay: Double? = nil) -> RepeatBehavior {
            RepeatBehavior(repetition: .periodic(count: count, delay: delay))
        }

        public static var continuous: RepeatBehavior { RepeatBehavior(repetition: .continuous) }
    }

    public func `repeat`(_ behavior: RepeatBehavior) -> SymbolEffectOptions { with(behavior.repetition) }

    public static func `repeat`(_ behavior: RepeatBehavior) -> SymbolEffectOptions {
        SymbolEffectOptions().repeat(behavior)
    }
}

@_spi(GameBridge) extension SymbolEffectOptions {
    public var speedOfEffect: Double { speedFactor }
    public var repetitionOfEffect: Repetition { repetition }
}

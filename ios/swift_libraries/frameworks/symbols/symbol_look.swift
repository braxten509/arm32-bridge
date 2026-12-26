// What a symbol effect does, in one value our own libraries can read.
//
// Used by the effects of this library, and by our SwiftUI and UIKit, which draw them.
// Uses nothing else.
//
// Main parts, in order: the kinds, the ways to move, the parts that move together, and the value itself.

@_spi(GameBridge) public struct SymbolLook: Hashable, Sendable {
    public enum Kind: Hashable, Sendable {
        case automatic, pulse, bounce, variableColor, scale, appear, disappear, replace, magicReplace
        case wiggle, rotate, breathe, drawOn, drawOff
    }

    public enum Motion: Hashable, Sendable {
        case usual, up, down, left, right, forward, backward, clockwise, counterClockwise
        case angle(Double)
        case downUp, upUp, offUp
        case plain, pulse
    }

    /// Which parts of the symbol move together.
    public enum Scope: Hashable, Sendable { case usual, byLayer, wholeSymbol, individually }

    public var kind: Kind
    public var motion = Motion.usual
    public var scope = Scope.usual
    /// For colors that run through the layers: there and back, all lit so far, and the rest hidden.
    public var isReversing: Bool?
    public var isCumulative: Bool?
    public var hidesInactiveLayers: Bool?

    init(_ kind: Kind) { self.kind = kind }

    func moving(_ motion: Motion) -> SymbolLook {
        var changed = self
        changed.motion = motion
        return changed
    }

    func over(_ scope: Scope) -> SymbolLook {
        var changed = self
        changed.scope = scope
        return changed
    }

    func setting<Value>(_ place: WritableKeyPath<SymbolLook, Value>, _ value: Value) -> SymbolLook {
        var changed = self
        changed[keyPath: place] = value
        return changed
    }
}

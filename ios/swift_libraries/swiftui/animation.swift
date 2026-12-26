// How a change moves from the old look to the new one.
//
// Used by `Transaction` and by the animating modifiers.
//
// Main parts, in order: `Animation`.

@usableFromInline
internal class AnimationBoxBase {}

@frozen
public struct Animation: Equatable {
    @usableFromInline
    internal var box: AnimationBoxBase
    public static func == (first: Animation, second: Animation) -> Bool { return first.box === second.box }
}

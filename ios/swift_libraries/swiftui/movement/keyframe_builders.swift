// Collects keyframe tracks and their segments from builder closures.
//
// Used by keyframe timelines and animators.
// Uses the track protocols to resolve the selected segments and tracks.
//
// Main parts, in order: segment groups, the segment builder, and the track builder.

private struct KeyframeSegments<Value: Animatable>: KeyframeTrackContent {
    let resolve: (inout _ResolvedKeyframeTrackContent<Value>) -> Void
    var body: Self { return self }

    func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<Value>) {
        resolve(&resolved)
    }
}

@resultBuilder
public struct KeyframeTrackContentBuilder<Value: Animatable> {
    public struct Conditional<ConditionalValue, First, Second>: KeyframeTrackContent
    where
        ConditionalValue == First.Value, First: KeyframeTrackContent, Second: KeyframeTrackContent,
        First.Value == Second.Value
    {
        public typealias Value = ConditionalValue
        let first: First?
        let second: Second?
        public var body: Self { return self }

        public func _resolve(into resolved: inout _ResolvedKeyframeTrackContent<ConditionalValue>) {
            first?._resolve(into: &resolved)
            second?._resolve(into: &resolved)
        }
    }

    public static func buildBlock() -> some KeyframeTrackContent<Value> {
        return KeyframeSegments<Value> { _ in }
    }

    public static func buildExpression<Segment>(_ expression: Segment) -> Segment
    where Segment: KeyframeTrackContent, Segment.Value == Value {
        return expression
    }

    public static func buildPartialBlock<Segment>(first: Segment) -> Segment
    where Segment: KeyframeTrackContent, Segment.Value == Value {
        return first
    }

    public static func buildPartialBlock(
        accumulated: some KeyframeTrackContent<Value>, next: some KeyframeTrackContent<Value>
    ) -> some KeyframeTrackContent<Value> {
        return KeyframeSegments<Value> { resolved in
            accumulated._resolve(into: &resolved)
            next._resolve(into: &resolved)
        }
    }

    public static func buildArray(
        _ components: [some KeyframeTrackContent<Value>]
    ) -> some KeyframeTrackContent<Value> {
        return KeyframeSegments<Value> { resolved in
            for component in components { component._resolve(into: &resolved) }
        }
    }

    public static func buildEither<First, Second>(first component: First) -> Conditional<Value, First, Second>
    where First: KeyframeTrackContent, Second: KeyframeTrackContent, First.Value == Value, Second.Value == First.Value {
        return Conditional(first: component, second: nil)
    }

    public static func buildEither<First, Second>(second component: Second) -> Conditional<Value, First, Second>
    where First: KeyframeTrackContent, Second: KeyframeTrackContent, First.Value == Value, Second.Value == First.Value {
        return Conditional(first: nil, second: component)
    }
}

private struct KeyframeTracks<Value>: Keyframes {
    let resolve: (inout _ResolvedKeyframes<Value>, Value, Value?) -> Void
    typealias Body = Never

    func _resolve(into resolved: inout _ResolvedKeyframes<Value>, initialValue: Value, initialVelocity: Value?) {
        resolve(&resolved, initialValue, initialVelocity)
    }
}

/// Builds keyframe tracks, or the segments of a single track.
///
/// Every member stands in the type itself, each with its own conditions: a member of a constrained extension
/// gets another name in the library than the one programs ask for.
@resultBuilder
public struct KeyframesBuilder<Value> {
    public static func buildExpression<Segment>(_ expression: Segment) -> Segment
    where Segment: KeyframeTrackContent, Segment.Value == Value {
        return expression
    }

    public static func buildArray(
        _ components: [some KeyframeTrackContent<Value>]
    ) -> some KeyframeTrackContent<Value> {
        return KeyframeTrackContentBuilder<Value>.buildArray(components)
    }

    public static func buildEither<First, Second>(
        first component: First
    ) -> KeyframeTrackContentBuilder<Value>.Conditional<Value, First, Second>
    where First: KeyframeTrackContent, Second: KeyframeTrackContent, First.Value == Value, Second.Value == First.Value {
        return KeyframeTrackContentBuilder<Value>.buildEither(first: component)
    }

    public static func buildEither<First, Second>(
        second component: Second
    ) -> KeyframeTrackContentBuilder<Value>.Conditional<Value, First, Second>
    where First: KeyframeTrackContent, Second: KeyframeTrackContent, First.Value == Value, Second.Value == First.Value {
        return KeyframeTrackContentBuilder<Value>.buildEither(second: component)
    }

    public static func buildPartialBlock<Segment>(first: Segment) -> Segment
    where Segment: KeyframeTrackContent, Segment.Value == Value {
        return first
    }

    public static func buildPartialBlock(
        accumulated: some KeyframeTrackContent<Value>, next: some KeyframeTrackContent<Value>
    ) -> some KeyframeTrackContent<Value> {
        return KeyframeTrackContentBuilder<Value>.buildPartialBlock(accumulated: accumulated, next: next)
    }

    public static func buildBlock() -> some KeyframeTrackContent<Value> where Value: Animatable {
        return KeyframeTrackContentBuilder<Value>.buildBlock()
    }

    public static func buildFinalResult<Content>(_ component: Content) -> KeyframeTrack<Value, Value, Content>
    where Content: KeyframeTrackContent, Content.Value == Value {
        return KeyframeTrack(content: { component })
    }

    public static func buildExpression<Content>(_ expression: Content) -> Content
    where Content: Keyframes, Content.Value == Value {
        return expression
    }

    public static func buildPartialBlock<Content>(first: Content) -> Content
    where Content: Keyframes, Content.Value == Value {
        return first
    }

    public static func buildPartialBlock(
        accumulated: some Keyframes<Value>, next: some Keyframes<Value>
    ) -> some Keyframes<Value> {
        return KeyframeTracks<Value> { resolved, initial, velocity in
            accumulated._resolve(into: &resolved, initialValue: initial, initialVelocity: velocity)
            next._resolve(into: &resolved, initialValue: initial, initialVelocity: velocity)
        }
    }

    public static func buildBlock() -> some Keyframes<Value> {
        return KeyframeTracks<Value> { _, _, _ in }
    }

    public static func buildFinalResult<Content>(_ component: Content) -> Content
    where Content: Keyframes, Content.Value == Value {
        return component
    }
}

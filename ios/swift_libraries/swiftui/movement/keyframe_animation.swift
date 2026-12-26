// Shows a view as it passes through keyframes or a sequence of phases.
//
// Used by programs and by the matching view modifiers.
// Uses the update clock, resolved tracks, and animation transactions.
//
// Main parts, in order: timeline sampling, keyframe animators, and phase animators.

import Foundation

public struct KeyframeTimeline<Value> {
    private let initial: Value
    private let resolved: _ResolvedKeyframes<Value>
    public let duration: TimeInterval

    public init(initialValue: Value, @KeyframesBuilder<Value> content: () -> some Keyframes<Value>) {
        self.init(start: initialValue, tracks: content())
    }

    fileprivate init(start: Value, tracks: some Keyframes<Value>) {
        initial = start
        var resolved = _ResolvedKeyframes<Value>()
        tracks._resolve(into: &resolved, initialValue: start, initialVelocity: nil)
        self.resolved = resolved
        duration = resolved.tracks.map { $0.duration }.max() ?? 0
    }

    public func value(time: Double) -> Value {
        var result = initial
        let time = max(0, min(duration, time))
        for track in resolved.tracks { track.insert(&result, time) }
        return result
    }

    public func value(progress: Double) -> Value { return value(time: progress * duration) }
}

private final class KeyframePlayback<Value> {
    var value: Value
    var timeline: KeyframeTimeline<Value>?
    var start: TimeInterval
    var trigger: Any?

    init(value: Value, start: TimeInterval, trigger: Any?) {
        self.value = value
        self.start = start
        self.trigger = trigger
    }
}

nonisolated public struct KeyframeAnimator<Value, KeyframePath, Content>: View
where KeyframePath: Keyframes, KeyframePath.Value == Value, Content: View {
    public typealias Body = Never
    let initial: Value
    let repeating: Bool
    let trigger: Any?
    let equal: (Any?, Any?) -> Bool
    let content: (Value) -> Content
    let tracks: (Value) -> KeyframePath

    nonisolated public init(
        initialValue: Value, repeating: Bool = true, @ViewBuilder content: @escaping (Value) -> Content,
        @KeyframesBuilder<Value> keyframes: @escaping (Value) -> KeyframePath
    ) {
        initial = initialValue
        self.repeating = repeating
        trigger = nil
        equal = { _, _ in true }
        self.content = content
        tracks = keyframes
    }

    nonisolated public init(
        initialValue: Value, trigger: some Equatable, @ViewBuilder content: @escaping (Value) -> Content,
        @KeyframesBuilder<Value> keyframes: @escaping (Value) -> KeyframePath
    ) {
        initial = initialValue
        repeating = false
        self.trigger = trigger
        equal = sameTrigger(trigger)
        self.content = content
        tracks = keyframes
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let animator = view.value
            let node = inputs.node
            let now = node.updates.now
            let known = node.kept["keyframe playback"] as? KeyframePlayback<Value>
            let playback = known ?? KeyframePlayback(value: animator.initial, start: now, trigger: animator.trigger)
            node.kept["keyframe playback"] = playback
            if !animator.equal(playback.trigger, animator.trigger) || (animator.repeating && playback.timeline == nil) {
                playback.trigger = animator.trigger
                playback.start = now
                let start = playback.value
                playback.timeline = KeyframeTimeline(start: start, tracks: node.reading { animator.tracks(start) })
            }
            if let timeline = playback.timeline {
                let elapsed = max(0, now - playback.start)
                let canRepeat = animator.repeating && timeline.duration > 0
                let time = canRepeat ? elapsed.truncatingRemainder(dividingBy: timeline.duration) : elapsed
                playback.value = timeline.value(time: time)
                if canRepeat || elapsed < timeline.duration { node.updates.keepMoving(node) }
            }
            return make(node.reading { animator.content(playback.value) }, 0, inputs)
        }
    }
}

private func sameTrigger<Trigger: Equatable>(_ trigger: Trigger) -> (Any?, Any?) -> Bool {
    return { ($0 as? Trigger) == ($1 as? Trigger) }
}

private final class PhasePlayback<Phase: Equatable> {
    var phases: [Phase]
    var index = 0
    var steps = 0
    var trigger: Any?
    var advancing = false

    init(_ phases: [Phase], _ trigger: Any?) {
        self.phases = phases
        self.trigger = trigger
    }
}

nonisolated public struct PhaseAnimator<Phase: Equatable, Content: View>: View {
    private let phases: [Phase]
    private let trigger: Any?
    private let loop: Bool
    private let equal: (Any?, Any?) -> Bool
    private let content: (Phase) -> Content
    private let animation: (Phase) -> Animation?

    nonisolated public init(
        _ phases: some Sequence<Phase>, @ViewBuilder content: @escaping (Phase) -> Content,
        animation: @escaping (Phase) -> Animation? = { _ in .default }
    ) {
        self.phases = Array(phases)
        self.content = content
        self.animation = animation
        trigger = nil
        loop = true
        equal = { _, _ in true }
    }

    nonisolated public init(
        _ phases: some Sequence<Phase>, trigger: some Equatable, @ViewBuilder content: @escaping (Phase) -> Content,
        animation: @escaping (Phase) -> Animation? = { _ in .default }
    ) {
        self.phases = Array(phases)
        self.content = content
        self.animation = animation
        self.trigger = trigger
        loop = false
        equal = sameTrigger(trigger)
    }

    nonisolated public var body: some View {
        return PhaseView(animator: self)
    }

    private struct PhaseView: View {
        let animator: PhaseAnimator
        typealias Body = Never

        nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { view.value.animator.makePhase(inputs) }
        }
    }

    private func makePhase(_ inputs: _ViewInputs) -> _ViewOutputs {
        guard !phases.isEmpty else { return .none }
        let node = inputs.node
        let playback = node.kept["phase playback"] as? PhasePlayback<Phase> ?? PhasePlayback(phases, trigger)
        node.kept["phase playback"] = playback
        if playback.phases != phases {
            playback.phases = phases
            playback.index = 0
        }
        if !equal(playback.trigger, trigger) {
            playback.trigger = trigger
            playback.steps = phases.count
        }
        if phases.count > 1, !playback.advancing, loop || playback.steps > 0 {
            playback.advancing = true
            let next = (playback.index + 1) % phases.count
            let motion = animation(phases[next])
            node.updates.afterwards { [weak node, weak playback] in
                guard let node, !node.isGone, let playback else { return }
                withAnimation(motion, completionCriteria: .logicallyComplete) {
                    playback.index = min(next, playback.phases.count - 1)
                    playback.steps = max(0, playback.steps - 1)
                    node.becomeStale()
                } completion: {
                    playback.advancing = false
                    if self.loop || playback.steps > 0 { node.updates.keepMoving(node) }
                    node.becomeStale()
                }
            }
        }
        return make(node.reading { content(phases[playback.index]) }, 0, inputs)
    }
}

extension View {
    nonisolated public func keyframeAnimator<Value>(
        initialValue: Value, repeating: Bool = true,
        @ViewBuilder content: @escaping @Sendable (PlaceholderContentView<Self>, Value) -> some View,
        @KeyframesBuilder<Value> keyframes: @escaping (Value) -> some Keyframes<Value>
    ) -> some View {
        modifier(
            KeyframeViewModifier { placeholder in
                KeyframeAnimator(
                    initialValue: initialValue, repeating: repeating, content: { content(placeholder, $0) },
                    keyframes: keyframes)
            })
    }

    nonisolated public func keyframeAnimator<Value>(
        initialValue: Value, trigger: some Equatable,
        @ViewBuilder content: @escaping @Sendable (PlaceholderContentView<Self>, Value) -> some View,
        @KeyframesBuilder<Value> keyframes: @escaping (Value) -> some Keyframes<Value>
    ) -> some View {
        modifier(
            KeyframeViewModifier { placeholder in
                KeyframeAnimator(
                    initialValue: initialValue, trigger: trigger, content: { content(placeholder, $0) },
                    keyframes: keyframes)
            })
    }
}

private struct KeyframeViewModifier<Original: View, Result: View>: ViewModifier {
    let result: (PlaceholderContentView<Original>) -> Result
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return changedByOwn(inputs, body) { changed, inputs in
            make(modifier.value.result(PlaceholderContentView(content: changed)), 0, inputs)
        }
    }
}

extension View {
    nonisolated public func phaseAnimator<Phase: Equatable>(
        _ phases: some Sequence<Phase>,
        @ViewBuilder content: @escaping (PlaceholderContentView<Self>, Phase) -> some View,
        animation: @escaping (Phase) -> Animation? = { _ in .default }
    ) -> some View {
        return modifier(
            KeyframeViewModifier { placeholder in
                PhaseAnimator(phases, content: { content(placeholder, $0) }, animation: animation)
            })
    }

    nonisolated public func phaseAnimator<Phase: Equatable>(
        _ phases: some Sequence<Phase>, trigger: some Equatable,
        @ViewBuilder content: @escaping (PlaceholderContentView<Self>, Phase) -> some View,
        animation: @escaping (Phase) -> Animation? = { _ in .default }
    ) -> some View {
        return modifier(
            KeyframeViewModifier { placeholder in
                PhaseAnimator(phases, trigger: trigger, content: { content(placeholder, $0) }, animation: animation)
            })
    }
}

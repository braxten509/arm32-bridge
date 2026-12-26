// Changes how a view looks while it is scrolled in and out of sight.
//
// Used by programs through `scrollTransition`. Uses `placed` in `visual_effects.swift` for how a place changes an
// effect, and `Movement` for those that move on their own.
//
// Main parts, in order: the phase, how a transition runs, how far a view is in, and the modifiers.

import CoreGraphics

@frozen
public enum ScrollTransitionPhase: Hashable, BitwiseCopyable {
    case topLeading
    case identity
    case bottomTrailing

    public var isIdentity: Bool { return self == .identity }

    public var value: Double {
        switch self {
        case .topLeading: return -1
        case .identity: return 0
        case .bottomTrailing: return 1
        }
    }
}

public struct ScrollTransitionConfiguration {
    /// How far a view must be in to be whole, in points from where it first shows.
    public struct Threshold {
        /// That many lengths of the view, of the way to the middle, and points.
        private var (views, middles, points): (Double, Double, Double)

        private init(views: Double = 0, middles: Double = 0) {
            (self.views, self.middles, points) = (views, middles, 0)
        }

        public static let visible = Threshold(views: 1)
        public static let hidden = Threshold()
        public static var centered: Threshold { return Threshold(middles: 1) }
        public static func visible(_ amount: Double) -> Threshold { return Threshold(views: amount) }

        public func interpolated(towards other: Threshold, amount: Double) -> Threshold {
            func between(_ part: KeyPath<Threshold, Double>) -> Double {
                return self[keyPath: part] + (other[keyPath: part] - self[keyPath: part]) * amount
            }
            var threshold = self
            (threshold.views, threshold.middles, threshold.points) = (
                between(\.views), between(\.middles), between(\.points)
            )
            return threshold
        }

        public func inset(by distance: Double) -> Threshold {
            var threshold = self
            threshold.points += distance
            return threshold
        }

        /// The points for a view of `length` in `room`; the middle is the furthest there is.
        fileprivate func distance(_ length: Double, in room: Double) -> Double {
            let middle = (length + room) / 2
            return min(views * length + middles * middle + points, middle)
        }
    }

    fileprivate enum Kind {
        /// Goes over by itself when the view passes the threshold.
        case animated
        /// Follows the scrolling.
        case interactive(UnitCurve)
        case identity
    }

    fileprivate var kind: Kind
    fileprivate var animation: Animation?
    fileprivate var threshold = Threshold.visible

    private init(kind: Kind, animation: Animation? = nil, threshold: Threshold = .visible) {
        (self.kind, self.animation, self.threshold) = (kind, animation, threshold)
    }

    public static func animated(_ animation: Animation = .default) -> ScrollTransitionConfiguration {
        return .init(kind: .animated, animation: animation, threshold: .visible(0.5))
    }
    public static let animated = ScrollTransitionConfiguration.animated()
    public static func interactive(timingCurve: UnitCurve = .easeInOut) -> ScrollTransitionConfiguration {
        return .init(kind: .interactive(timingCurve))
    }
    public static let interactive = ScrollTransitionConfiguration.interactive()
    public static let identity = ScrollTransitionConfiguration(kind: .identity)

    public func animation(_ animation: Animation) -> ScrollTransitionConfiguration {
        var configuration = self
        configuration.animation = animation
        return configuration
    }

    public func threshold(_ threshold: Threshold) -> ScrollTransitionConfiguration {
        var configuration = self
        configuration.threshold = threshold
        return configuration
    }

    /// How much of the outer look there is, from 1 to 0, for a view that is `distance` in.
    fileprivate func share(_ distance: Double, _ length: Double, in room: Double) -> Double {
        let whole = threshold.distance(length, in: room)
        switch kind {
        case .identity: return 0
        case .animated: return distance >= whole ? 0 : 1
        case let .interactive(curve):
            guard whole > 0 else { return 1 }
            return 1 - curve.value(at: min(max(distance / whole, 0), 1))
        }
    }
}

private struct ScrollTransitionModifier<Effect: VisualEffect>: ViewModifier {
    let (first, last): (ScrollTransitionConfiguration, ScrollTransitionConfiguration)
    let axis: Axis?
    let effect: @Sendable (EmptyVisualEffect, ScrollTransitionPhase) -> Effect
    typealias Body = Never

    nonisolated init(
        _ first: ScrollTransitionConfiguration, _ last: ScrollTransitionConfiguration, _ axis: Axis?,
        _ effect: @escaping @Sendable (EmptyVisualEffect, ScrollTransitionPhase) -> Effect
    ) { (self.first, self.last, self.axis, self.effect) = (first, last, axis, effect) }

    /// Where a view is on its way: 1 before it comes in at the end, 0 when whole, -1 once it left at the start.
    nonisolated private func progress(_ spot: Spot, isMirrored: Bool) -> (amount: Double, animation: Animation?) {
        guard spot.spaces[ScrollSpaceName(axis: nil)] != nil else { return (0, nil) }
        let axis = axis ?? (spot.spaces[ScrollSpaceName(axis: .vertical)] != nil ? .vertical : .horizontal)
        guard let around = spot.spaces[ScrollSpaceName(axis: axis)] else { return (1, nil) }
        let (view, room) = (
            spot.onScreen(CGRect(origin: .zero, size: spot.rectangle.size)), around.onScreen(around.visible)
        )
        let length = Double(view.size[axis])
        func share(_ configuration: ScrollTransitionConfiguration, _ distance: CGFloat) -> Double {
            return configuration.share(Double(distance), length, in: Double(room.size[axis]))
        }
        var fromEnd = room.origin[axis] + room.size[axis] - view.origin[axis]
        var fromStart = view.origin[axis] + view.size[axis] - room.origin[axis]
        if axis == .horizontal, isMirrored { swap(&fromEnd, &fromStart) }
        let end = share(last, fromEnd)
        if end > 0 { return (end, last.animation) }
        let start = share(first, fromStart)
        // One that is whole again gets there in the way of the side it came from.
        return start > 0 ? (-start, first.animation) : (0, fromEnd < fromStart ? last.animation : first.animation)
    }

    nonisolated static func _makeView(
        modifier: _GraphValue<ScrollTransitionModifier<Effect>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let transition = modifier.value
        let looks = inputs.node.reading {
            [ScrollTransitionPhase.topLeading, .identity, .bottomTrailing]
                .map { transition.effect(EmptyVisualEffect(), $0) }
        }
        let (node, updates) = (inputs.node, inputs.node.updates)
        return placed(body(_Graph(), inputs), inputs) { spot in
            spot.isWatched = true
            let isMirrored = inputs.environment.layoutDirection == .rightToLeft
            let (goal, animation) = transition.progress(spot, isMirrored: isMirrored)
            let movement = node.kept["progress"] as? Movement<Double> ?? Movement(goal)
            node.kept["progress"] = movement
            movement.go(to: goal, Transaction(animation: animation), inputs.environment, at: updates.now)
            let amount = movement.isMoving ? movement.value(at: updates.now) : goal
            if movement.isMoving { updates.keepMoving() }
            guard amount != 0 else { return looks[1] }
            var shown = looks[1]
            let outer = looks[amount < 0 ? 0 : 2].animatableData
            var way = outer - shown.animatableData
            way.scale(by: abs(amount))
            shown.animatableData += way
            return shown
        }
    }
}

extension View {
    nonisolated public func scrollTransition(
        _ configuration: ScrollTransitionConfiguration = .interactive, axis: Axis? = nil,
        transition: @escaping @Sendable (EmptyVisualEffect, ScrollTransitionPhase) -> some VisualEffect
    ) -> some View { return modifier(ScrollTransitionModifier(configuration, configuration, axis, transition)) }

    nonisolated public func scrollTransition(
        topLeading: ScrollTransitionConfiguration, bottomTrailing: ScrollTransitionConfiguration, axis: Axis? = nil,
        transition: @escaping @Sendable (EmptyVisualEffect, ScrollTransitionPhase) -> some VisualEffect
    ) -> some View { return modifier(ScrollTransitionModifier(topLeading, bottomTrailing, axis, transition)) }
}

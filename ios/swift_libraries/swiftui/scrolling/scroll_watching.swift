// Tells programs what a scrolled view does: where it is, what it is doing, and which views are seen.
//
// Used by programs. Uses `ScrollWatcher` for the scrolled view below, and `Spot` for a view inside of one.
//
// Main parts, in order: place and phase, views that are seen, marking views as targets, and indicators.

import CoreGraphics

private struct ScrollGeometryModifier<Value: Equatable>: ViewModifier {
    let transform: (ScrollGeometry) -> Value
    let action: (Value, Value) -> Void
    typealias Body = Never
    nonisolated init(_ transform: @escaping (ScrollGeometry) -> Value, _ action: @escaping (Value, Value) -> Void) {
        (self.transform, self.action) = (transform, action)
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<ScrollGeometryModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (node, transform, action) = (inputs.node, modifier.value.transform, modifier.value.action)
        return watchingScroll(inputs, body) { watcher in
            watcher.geometryChanged = { [unowned node] geometry in
                let now = transform(geometry)
                let last = (node.kept["geometry"] as? Kept<Value>)?.value
                guard last != now else { return }
                node.kept["geometry"] = Kept(value: now)
                node.updates.afterwards(.changed) { action(last ?? now, now) }
            }
        }
    }
}

private struct ScrollPhaseModifier: ViewModifier {
    let action: (ScrollPhase, ScrollPhase, ScrollPhaseChangeContext) -> Void
    typealias Body = Never
    nonisolated init(_ action: @escaping (ScrollPhase, ScrollPhase, ScrollPhaseChangeContext) -> Void) {
        self.action = action
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<ScrollPhaseModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return watchingScroll(inputs, body) { $0.phaseChanged = modifier.value.action }
    }
}

extension View {
    nonisolated public func onScrollGeometryChange<Value: Equatable>(
        for type: Value.Type, of transform: @escaping (ScrollGeometry) -> Value,
        action: @escaping (_ oldValue: Value, _ newValue: Value) -> Void
    ) -> some View { return modifier(ScrollGeometryModifier(transform, action)) }
    nonisolated public func onScrollPhaseChange(
        _ action: @escaping (_ oldPhase: ScrollPhase, _ newPhase: ScrollPhase) -> Void
    ) -> some View { return modifier(ScrollPhaseModifier { before, now, _ in action(before, now) }) }
    nonisolated public func onScrollPhaseChange(
        _ action:
            @escaping (_ oldPhase: ScrollPhase, _ newPhase: ScrollPhase, _ context: ScrollPhaseChangeContext)
            -> Void
    ) -> some View { return modifier(ScrollPhaseModifier(action)) }
}

// MARK: Which views are seen

extension CGRect {
    /// How much of this rectangle lies in `other`, from 0 to 1.
    fileprivate func share(in other: CGRect) -> Double {
        let width = min(right, other.right) - max(left, other.left)
        let height = min(bottom, other.bottom) - max(top, other.top)
        guard width > 0, height > 0, size.width > 0, size.height > 0 else { return 0 }
        return Double(width * height / (size.width * size.height))
    }
}

private struct VisibilityModifier: ViewModifier {
    let threshold: Double
    let action: (Bool) -> Void
    typealias Body = Never
    nonisolated init(_ threshold: Double, _ action: @escaping (Bool) -> Void) {
        (self.threshold, self.action) = (threshold, action)
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<VisibilityModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (node, threshold, action) = (inputs.node, modifier.value.threshold, modifier.value.action)
        let (outputs, spot) = spotted(body(_Graph(), inputs), inputs)
        node.updates.watch(node) { [unowned node] in
            guard spot.isKnown, let around = spot.spaces[ScrollSpaceName(axis: nil)] else { return }
            let place = spot.onScreen(CGRect(origin: .zero, size: spot.rectangle.size))
            let isSeen = !node.isAway && place.share(in: around.onScreen(around.visible)) >= threshold
            guard node.kept["seen"] as? Bool != isSeen else { return }
            node.kept["seen"] = isSeen
            node.updates.afterwards(.changed) { action(isSeen) }
        }
        return outputs
    }
}

private struct TargetVisibilityModifier<ID: Hashable>: ViewModifier {
    let threshold: Double
    let action: ([ID]) -> Void
    typealias Body = Never
    nonisolated init(_ threshold: Double, _ action: @escaping ([ID]) -> Void) {
        (self.threshold, self.action) = (threshold, action)
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<TargetVisibilityModifier<ID>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (node, threshold, action) = (inputs.node, modifier.value.threshold, modifier.value.action)
        return watchingScroll(inputs, body) { watcher in
            watcher.targetsMoved = { [unowned node] targets, visible in
                let seen = targets.filter { $0.place.share(in: visible) >= threshold }
                    .compactMap { target in target.name.lazy.compactMap { $0.base as? ID }.first }
                guard node.kept["targets"] as? [ID] != seen else { return }
                node.kept["targets"] = seen
                node.updates.afterwards(.changed) { action(seen) }
            }
        }
    }
}

extension View {
    nonisolated public func onScrollVisibilityChange(
        threshold: Double = 0.5, _ action: @escaping (Bool) -> Void
    ) -> some View { return modifier(VisibilityModifier(threshold, action)) }
    nonisolated public func onScrollTargetVisibilityChange<ID: Hashable>(
        idType: ID.Type, threshold: Double = 0.5, _ action: @escaping ([ID]) -> Void
    ) -> some View { return modifier(TargetVisibilityModifier(threshold, action)) }
}

// MARK: Targets

/// Marks the views in the next stack or grid inside as those that the scrolled view may come to rest at.
private struct TargetLayoutModifier: ViewModifier {
    let isEnabled: Bool
    typealias Body = Never
    nonisolated init(_ isEnabled: Bool) { self.isEnabled = isEnabled }
    nonisolated static func _makeView(
        modifier: _GraphValue<TargetLayoutModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inside = inputs
        inside.around.isMarkingTargets = modifier.value.isEnabled
        return body(_Graph(), inside)
    }
}

/// Marks one view as such.
private struct TargetModifier: ViewModifier {
    let isEnabled: Bool
    typealias Body = Never
    nonisolated init(_ isEnabled: Bool) { self.isEnabled = isEnabled }
    nonisolated static func _makeView(
        modifier: _GraphValue<TargetModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        return modifier.value.isEnabled ? made.changing { $0.marked(inputs.around.scrolled) } : made
    }
}

extension Item {
    /// The same part, which tells `area` that it may come to rest at it.
    func marked(_ area: ScrolledArea?) -> Item {
        let names = identities
        return placed { [weak area] whole, look, host, place in
            area?.mark(names, whole.rectangle, look, host)
            place(whole, look, host)
        }
    }
}

extension View {
    nonisolated public func scrollTargetLayout(isEnabled: Bool = true) -> some View {
        return modifier(TargetLayoutModifier(isEnabled))
    }
    nonisolated public func scrollTarget(isEnabled: Bool = true) -> some View {
        return modifier(TargetModifier(isEnabled))
    }
}

// MARK: Indicators

private struct FlashModifier<Value: Equatable>: ViewModifier {
    let value: Value
    let isAtFirst: Bool
    typealias Body = Never
    nonisolated init(_ value: Value, isAtFirst: Bool) { (self.value, self.isAtFirst) = (value, isAtFirst) }
    nonisolated static func _makeView(
        modifier: _GraphValue<FlashModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (node, flash) = (inputs.node, modifier.value)
        let last = node.kept["flash"] as? Kept<Value>
        node.kept["flash"] = Kept(value: flash.value)
        var isWanted = last.map { $0.value != flash.value } ?? flash.isAtFirst
        return watchingScroll(inputs, body) { watcher in
            watcher.flash = {
                defer { isWanted = false }
                return isWanted
            }
        }
    }
}

extension View {
    nonisolated public func scrollIndicatorsFlash(trigger value: some Equatable) -> some View {
        return modifier(FlashModifier(value, isAtFirst: false))
    }
    nonisolated public func scrollIndicatorsFlash(onAppear: Bool) -> some View {
        return modifier(FlashModifier(0, isAtFirst: onAppear))
    }
}

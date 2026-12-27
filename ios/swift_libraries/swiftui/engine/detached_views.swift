// Shows a view where a program places its detached placeholder.
//
// Used by views that pass their content to a different container.
// Uses node identity to keep the content alive across changes.
//
// Main parts, in order: captured content, placeholder, and view builder.

import CoreGraphics

private final class DetachedPlacement {
    let spot = Spot()
    var source: Place?
    /// What the placeholder made, for the preferences that are told where the view came from.
    var shown: _ViewOutputs?
}

private struct DetachedContent {
    let view: AnyView
    let inputs: _ViewInputs
    let placement: DetachedPlacement
    let preferenceTypes: PreferenceTypes
}

nonisolated public struct _DetachedPlaceholder<Detached: _Detachable>: View {
    fileprivate let content: DetachedContent
    public typealias Body = Never

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let captured = view.value.content
        let properties = Detached.detachedProperties
        var inside = inputs
        if properties.contains(.environment) { inside.environment = captured.inputs.environment }
        if properties.contains(.transaction) { inside.around.changes = captured.inputs.around.changes }
        if properties.contains(.layout) {
            let source = captured.inputs.around
            inside.around.axis = source.axis
            inside.around.isListed = source.isListed
            inside.around.isMarkingTargets = source.isMarkingTargets
        }
        if properties.contains(.position) { inside.around.spaces = captured.inputs.around.spaces }
        inside.around.preferenceTypes = captured.preferenceTypes
        let made = make(captured.view, "detached content", inside)
        let detached = made.changing { item in
            Item(size: { offer in
                if properties.contains(.dimensions), let source = captured.placement.source {
                    return item.size(source.offer)
                }
                return item.size(offer)
            }, place: { place, look, host in
                let source = captured.placement.source
                let rectangle = placedRectangle(
                    place.rectangle, source: source, captured: captured, properties: properties, look: look, host: host)
                let offer = properties.contains(.layout) ? source?.offer ?? place.offer : place.offer
                item.place(Place(rectangle, offer), look, host)
            }).keepingTraits(of: item)
        }
        captured.placement.shown = detached
        return _ViewOutputs(entries: detached.entries) { identifier in
            return captured.preferenceTypes.matches(identifier, Detached.self) ? detached.preferences(identifier) : []
        }
    }
}

private func placedRectangle(
    _ target: CGRect, source: Place?, captured: DetachedContent, properties: _DetachableProperties,
    look: Look, host: PartsView
) -> CGRect {
    guard let source else { return target }
    var rectangle = target
    if properties.contains(.dimensions) { rectangle.size = source.rectangle.size }
    if properties.contains(.position) {
        let spot = captured.placement.spot
        let original = CGRect(origin: .zero, size: rectangle.size)
        let global = spot.onScreen(original)
        rectangle.origin = look.laidOut(host.convert(global, from: nil)).origin
    }
    return rectangle
}

extension Item {
    fileprivate func keepingTraits(of original: Item) -> Item {
        var item = self
        item.traits = original.traits
        item.spacing = original.spacing
        item.guide = original.guide
        item.identities = original.identities
        item.section = original.section
        item.isLeaving = original.isLeaving
        return item
    }
}

@frozen
nonisolated public struct _DetachedView<Detached: _Detachable, Content: View, Child: View>: View {
    public var content: Content
    public var transform: (_DetachedPlaceholder<Detached>) -> Child
    public typealias Body = Never

    nonisolated public init(content: Content, transform: @escaping (_DetachedPlaceholder<Detached>) -> Child) {
        (self.content, self.transform) = (content, transform)
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let holder = view.value
        let placement = DetachedPlacement()
        let preferenceTypes = inputs.around.preferenceTypes ?? PreferenceTypes()
        let content = DetachedContent(
            view: AnyView(holder.content), inputs: inputs, placement: placement, preferenceTypes: preferenceTypes)
        let child = inputs.node.reading { holder.transform(_DetachedPlaceholder(content: content)) }
        let made = make(child, "detached layout", inputs).changing { item in
            item.placed { place, look, host, run in
                placement.source = place
                placement.spot.note(place.rectangle, look, host)
                run(place, look, host)
            }
        }
        // The other preferences must not be lost just because the placeholder does not tell them.
        return _ViewOutputs(entries: made.entries) { identifier in
            let told = made.preferences(identifier)
            guard let shown = placement.shown, !preferenceTypes.matches(identifier, Detached.self) else { return told }
            return told + shown.preferences(identifier)
        }
    }
}

extension View {
    @MainActor @preconcurrency
    public func _detached<Detached: _Detachable, Child: View>(
        with _: Detached.Type = Detached.self, _ transform: @escaping (_DetachedPlaceholder<Detached>) -> Child
    ) -> some View {
        return _DetachedView(content: self, transform: transform)
    }

    @MainActor @preconcurrency
    public func _detached<Child: View>(_ transform: @escaping (_DetachedPlaceholder<_EmptyDetached>) -> Child)
        -> some View {
        return _DetachedView(content: self, transform: transform)
    }
}

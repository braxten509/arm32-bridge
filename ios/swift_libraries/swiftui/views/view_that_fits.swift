// `ViewThatFits`: shows the first of several views that has enough room.
//
// Used by programs. Uses `LaterView`: only the view that is shown is on the screen for those inside.
//
// Main parts, in order: the view, and `_SizeFittingRoot`, which chooses.

import CoreGraphics

@frozen
nonisolated public struct ViewThatFits<Content: View>: View {
    @usableFromInline
    internal var _tree: _VariadicView.Tree<_SizeFittingRoot, Content>
    public typealias Body = Never

    @inlinable
    nonisolated public init(in axes: Axis.Set = [.horizontal, .vertical], @ViewBuilder content: () -> Content) {
        _tree = .init(_SizeFittingRoot(axes: axes)) { content() }
    }

    public static func _makeView(view: _GraphValue<ViewThatFits<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return _VariadicView.Tree._makeView(view: _GraphValue(view.value._tree), inputs: inputs)
    }
}

@frozen
nonisolated public struct _SizeFittingRoot: _VariadicView.UnaryViewRoot, BitwiseCopyable, Sendable {
    @usableFromInline
    internal var axes: Axis.Set
    public typealias Body = Never

    @inlinable
    nonisolated internal init(axes: Axis.Set) { self.axes = axes }

    public static func _makeView(
        root: _GraphValue<_SizeFittingRoot>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        let axes = root.value.axes
        let node = inputs.node
        var inside = inputs
        inside.around.gatherer = node.number
        let made = body(_Graph(), inside).made
        return _ViewOutputs(
            items: { [unowned node] in
                let views = choices(made.entries())
                return [fitting(views, axes, node)]
            }, preferences: made.preferences)
    }
}

/// A view to choose, with its node if it was made for this.
private struct Choice {
    let item: Item
    let later: LaterView?
}

private func choices(_ entries: [ListEntry], _ later: LaterView? = nil) -> [Choice] {
    return entries.flatMap { entry -> [Choice] in
        switch entry {
        case let .part(item): return item.isLeaving ? [] : [Choice(item: item, later: later)]
        case let .later(view): return choices(view.openedOut(), view)
        }
    }
}

/// The first of `views` that is no larger than an offer at its usual size, or else the last.
private func fitting(_ views: [Choice], _ axes: Axis.Set, _ node: Node) -> Item {
    func choose(_ offer: ProposedViewSize) -> Choice? {
        return views.dropLast().first { view in
            let size = view.item.size(.unspecified)
            return (!axes.contains(.horizontal) || size.width <= offer.width ?? .infinity)
                && (!axes.contains(.vertical) || size.height <= offer.height ?? .infinity)
        } ?? views.last
    }
    var item = Item(
        size: { choose($0)?.item.size($0) ?? .zero },
        place: { place, look, host in
            guard let chosen = choose(place.offer) else { return }
            for view in views where view.later?.key != chosen.later?.key { view.later?.node()?.setAway(true) }
            chosen.later?.node()?.setAway(false)
            chosen.item.place(place, look, host)
        })
    item.guide = { key, size in choose(ProposedViewSize(size))?.item.guide(key, size) }
    if let first = views.first {
        item.spacing = views.dropFirst().reduce(first.item.spacing) { $0.union($1.item.spacing) }
    }
    return item
}

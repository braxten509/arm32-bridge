// Frames and margins that a view takes from what it is in: a scrolled view, or the screen.
//
// Used by programs. Uses `ScrolledArea` for the room of a scrolled view, and the safe part of the screen otherwise.
//
// Main parts, in order: the frames, the modifier behind them, and the margins.

import CoreGraphics

extension View {
    nonisolated public func containerRelativeFrame(_ axes: Axis.Set, alignment: Alignment = .center) -> some View {
        return modifier(RelativeFrame(axes: axes, alignment: alignment) { length, _ in length })
    }

    /// Takes `span` of `count` equal parts, with `spacing` between them.
    nonisolated public func containerRelativeFrame(
        _ axes: Axis.Set, count: Int, span: Int = 1, spacing: CGFloat, alignment: Alignment = .center
    ) -> some View {
        return modifier(
            RelativeFrame(axes: axes, alignment: alignment) { length, _ in
                let part = (length - spacing * CGFloat(count - 1)) / CGFloat(count)
                return part * CGFloat(span) + spacing * CGFloat(span - 1)
            })
    }

    nonisolated public func containerRelativeFrame(
        _ axes: Axis.Set, alignment: Alignment = .center, _ length: @escaping (CGFloat, Axis) -> CGFloat
    ) -> some View { return modifier(RelativeFrame(axes: axes, alignment: alignment, length: length)) }
}

private struct RelativeFrame: ViewModifier {
    let axes: Axis.Set
    let alignment: Alignment
    let length: (CGFloat, Axis) -> CGFloat
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<RelativeFrame>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let frame = modifier.value
        let updates = inputs.node.updates
        return body(_Graph(), inputs).changing { [scrolled = inputs.around.scrolled] item in
            func length(_ axis: Axis) -> CGFloat? {
                guard frame.axes.contains(axis == .horizontal ? .horizontal : .vertical) else { return nil }
                scrolled?.isRoomAsked = true
                let room = scrolled?.containerSize ?? updates.host?.safeSize ?? .zero
                return max(frame.length(room[axis], axis), 0)
            }
            return framed(item, width: length(.horizontal), height: length(.vertical), frame.alignment)
        }
    }
}

// MARK: Margins

/// The margins of the scrolled view around, or those that an iPhone gives a screen.
func containerMargins(_ scrolled: ScrolledArea?) -> EdgeInsets {
    return scrolled?.settings.contentMargins ?? EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16)
}

extension View {
    /// Keeps the view within the margins of what `guide` names; with an `alignment` it lies there in all the room.
    nonisolated public func contentMargins(
        for guide: ContentMarginGuide, edges: Edge.Set = .all, alignment: Alignment? = nil
    ) -> some View { return modifier(GuideMargins(edges: edges, alignment: alignment)) }
}

private struct GuideMargins: ViewModifier {
    let edges: Edge.Set
    let alignment: Alignment?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<GuideMargins>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (edges, alignment) = (modifier.value.edges, modifier.value.alignment)
        return body(_Graph(), inputs).changing { [scrolled = inputs.around.scrolled] item in
            let kept = item.padded(containerMargins(scrolled).only(edges))
            guard let alignment else { return kept }
            let all = Limits(least: nil, ideal: nil, most: .infinity)
            return framed(
                kept, edges.isDisjoint(with: .horizontal) ? Limits() : all,
                edges.isDisjoint(with: .vertical) ? Limits() : all, alignment)
        }
    }
}

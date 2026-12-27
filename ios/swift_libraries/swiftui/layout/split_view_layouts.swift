// Lays out side-by-side or stacked split content on compact screens.
//
// Used by programs that construct a split view.
// Measures each pane before deciding whether they fit across the screen.
//
// Main parts, in order: split containers, arrangement, and pane sizing.

import CoreGraphics

nonisolated public struct HSplitView<Content: View>: View {
    private let content: Content
    public typealias Body = Never

    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeSplitPanes(view.value.content, across: true, inputs: inputs)
    }
}

nonisolated public struct VSplitView<Content: View>: View {
    private let content: Content
    public typealias Body = Never

    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeSplitPanes(view.value.content, across: false, inputs: inputs)
    }
}

private func makeSplitPanes<Content: View>(_ content: Content, across: Bool, inputs: _ViewInputs) -> _ViewOutputs {
    var inside = inputs
    inside.around.isListed = true
    let made = make(content, "panes", inside)
    return made.gathering { [arranged($0, SplitPaneLayout(across: across), inputs)] }
}

private struct SplitPaneLayout: Layout {
    let across: Bool

    private func paneProposals(_ width: CGFloat?, _ panes: LayoutSubviews) -> (Bool, [CGFloat?]) {
        guard across, !panes.isEmpty else { return (false, panes.map { _ in width }) }
        let minimum = panes.map { min(max($0.sizeThatFits(.zero).width, 160), $0.sizeThatFits(.unspecified).width) }
        let needed = minimum.reduce(0, +)
        guard let width else { return (true, panes.map { _ in nil }) }
        guard width >= needed else { return (false, panes.map { _ in width }) }
        let extra = (width - needed) / CGFloat(panes.count)
        return (true, minimum.map { $0 + extra })
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout Void) -> CGSize {
        let (horizontal, widths) = paneProposals(proposal.width, subviews)
        let sizes = zip(subviews, widths).map { view, width in
            view.sizeThatFits(ProposedViewSize(width: width, height: horizontal ? proposal.height : nil))
        }
        if horizontal {
            return CGSize(
                width: proposal.width ?? sizes.map(\.width).reduce(0, +), height: sizes.map(\.height).max() ?? 0
            )
        }
        return CGSize(width: sizes.map(\.width).max() ?? 0, height: sizes.map(\.height).reduce(0, +))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout Void) {
        let (horizontal, widths) = paneProposals(proposal.width, subviews)
        var point = bounds.origin
        for (pane, width) in zip(subviews, widths) {
            let offer = ProposedViewSize(width: width, height: horizontal ? bounds.size.height : nil)
            let size = pane.sizeThatFits(offer)
            pane.place(at: point, proposal: offer)
            if horizontal { point.x += width ?? size.width } else { point.y += size.height }
        }
    }
}

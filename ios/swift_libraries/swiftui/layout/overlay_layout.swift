// Places several views over one another using one view as the size reference.
//
// Used by views built around the overlay root.
// Uses the layout engine to measure and place each child.
//
// Main parts, in order: the root and its measurements.

import CoreGraphics

nonisolated public struct _OverlayLayout: _VariadicView.UnaryViewRoot, Animatable, Layout {
    private let contentIndex: Int?
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    public typealias Cache = Void

    nonisolated public init(contentIndex: Int? = nil) { self.contentIndex = contentIndex }

    public static func _makeView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs).made
        return made.gathering { [arranged($0, root.value, inputs)] }
    }

    public static var layoutProperties: LayoutProperties { return LayoutProperties() }

    nonisolated public func sizeThatFits(
        proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout Void
    ) -> CGSize {
        if let contentIndex, subviews.indices.contains(contentIndex) {
            return subviews[contentIndex].sizeThatFits(proposal)
        }
        return subviews.reduce(CGSize.zero) { result, view in
            let size = view.sizeThatFits(proposal)
            return CGSize(width: max(result.width, size.width), height: max(result.height, size.height))
        }
    }

    nonisolated public func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: LayoutSubviews, cache: inout Void
    ) {
        let overlayProposal = ProposedViewSize(bounds.size)
        for index in subviews.indices {
            subviews[index].place(
                at: bounds.middle, anchor: .center, proposal: index == contentIndex ? proposal : overlayProposal)
        }
    }
}

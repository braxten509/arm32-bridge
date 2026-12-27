// Gives a modifier the bounds of the scrolled view around it.
//
// Used by programs that change a view when the visible bounds change.
// Uses the layout watcher to notice a new size or offset.
//
// Main parts, in order: the two modifiers and their shared layout watcher.

import CoreGraphics

@frozen
nonisolated public struct _ScrollViewBoundsModifier<Result: ViewModifier>: ViewModifier {
    public var transform: (CGRect?) -> Result
    public typealias Body = Never

    nonisolated public init(transform: @escaping (CGRect?) -> Result) { self.transform = transform }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return respondingToScrollBounds(inputs, body) { _, bounds in modifier.value.transform(bounds) }
    }
}

@frozen
nonisolated public struct _ScrollViewBoundsModifier2<Result: ViewModifier>: ViewModifier {
    public var transform: (CGSize, CGRect?) -> Result
    public typealias Body = Never

    nonisolated public init(transform: @escaping (CGSize, CGRect?) -> Result) { self.transform = transform }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return respondingToScrollBounds(inputs, body, modifier.value.transform)
    }
}

private func respondingToScrollBounds<Result: ViewModifier>(
    _ inputs: _ViewInputs, _ body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs,
    _ transform: (CGSize, CGRect?) -> Result
) -> _ViewOutputs {
    let node = inputs.node
    let area = inputs.around.scrolled
    let geometry = area?.geometry
    let result = node.reading { transform(geometry?.contentSize ?? .zero, geometry?.visibleRect) }
    if let area {
        node.updates.watch(node) { [weak node, weak area] in
            guard let node, let area, area.geometry != geometry else { return }
            node.isStale = true
            node.again?(node.environment)
            node.updates.arrangeAgain()
        }
    }
    return Result._makeView(modifier: _GraphValue(result), inputs: inputs, body: body)
}

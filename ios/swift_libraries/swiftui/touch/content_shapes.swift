// Sets the outline used to determine where a view receives touches.
//
// Used by views with a custom interaction shape.
// Uses layout placement and the paths made by shapes.
//
// Main parts, in order: shape modifiers and view entry points.

import CoreGraphics

@frozen nonisolated public struct _ContentShapeModifier<Bounds: Shape>: ViewModifier {
    @usableFromInline let shape: Bounds
    @usableFromInline let eoFill: Bool
    public typealias Body = Never

    @usableFromInline init(shape: Bounds, eoFill: Bool) { (self.shape, self.eoFill) = (shape, eoFill) }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let changed = _ContentShapeKindModifier(shape: modifier.value.shape, eoFill: modifier.value.eoFill,
                                                kind: .interaction)
        return _ContentShapeKindModifier<Bounds>._makeView(modifier: _GraphValue(changed), inputs: inputs, body: body)
    }
}

@frozen nonisolated public struct _ContentShapeKindModifier<Bounds: Shape>: ViewModifier {
    @usableFromInline let shape: Bounds
    @usableFromInline let eoFill: Bool
    @usableFromInline let kind: ContentShapeKinds
    public typealias Body = Never

    @usableFromInline init(shape: Bounds, eoFill: Bool, kind: ContentShapeKinds) {
        (self.shape, self.eoFill, self.kind) = (shape, eoFill, kind)
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let choice = modifier.value
        let outputs = body(_Graph(), inputs)
        guard choice.kind.contains(.interaction) else { return outputs }
        return outputs.changing { item in
            item.looking { look, _ in
                look.touchShape = { point, bounds in
                    choice.shape.path(in: bounds).contains(point, eoFill: choice.eoFill)
                }
            }
        }
    }
}

extension View {
    nonisolated public func contentShape<S: Shape>(_ shape: S, eoFill: Bool = false) -> some View {
        return modifier(_ContentShapeModifier(shape: shape, eoFill: eoFill))
    }

    nonisolated public func contentShape<S: Shape>(
        _ kind: ContentShapeKinds, _ shape: S, eoFill: Bool = false
    ) -> some View {
        return modifier(_ContentShapeKindModifier(shape: shape, eoFill: eoFill, kind: kind))
    }
}

// Clips scrolled content to a supplied shape.
//
// Used by views that set a scroll clip.
// Uses the existing shape mask and the setting for rectangular clipping.
//
// Main parts, in order: shape clipping and optional shape clipping.

@frozen
nonisolated public struct _ScrollClipEffect<ClipShape: Shape>: ViewModifier, Animatable {
    public var shape: ClipShape
    public typealias Body = Never
    public typealias AnimatableData = ClipShape.AnimatableData

    nonisolated public init(shape: ClipShape) { self.shape = shape }

    nonisolated public var animatableData: AnimatableData {
        get { return shape.animatableData }
        set { shape.animatableData = newValue }
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = _ClipEffect(shape: modifier.value.shape)
        return _ClipEffect<ClipShape>._makeView(modifier: _GraphValue(effect), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _EnabledScrollClipEffect<ClipShape: Shape>: ViewModifier, Animatable {
    public var shape: ClipShape
    public var isEnabled: Bool
    public typealias Body = Never
    public typealias AnimatableData = ClipShape.AnimatableData

    nonisolated public init(shape: ClipShape, isEnabled: Bool) {
        (self.shape, self.isEnabled) = (shape, isEnabled)
    }

    nonisolated public var animatableData: AnimatableData {
        get { return shape.animatableData }
        set { shape.animatableData = newValue }
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inside = inputs
        inside.environment.scroll.isClipped = modifier.value.isEnabled
        guard modifier.value.isEnabled else { return body(_Graph(), inside) }
        let effect = _ScrollClipEffect(shape: modifier.value.shape)
        return _ScrollClipEffect<ClipShape>._makeView(modifier: _GraphValue(effect), inputs: inside, body: body)
    }
}

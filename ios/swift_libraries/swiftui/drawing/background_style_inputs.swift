// Passes a background style to the views that read it.
//
// Used by background-style modifiers and shapes.
// Uses the inherited drawing settings.
//
// Main parts, in order: environment access and view inputs.

extension EnvironmentValues {
    public var backgroundStyle: AnyShapeStyle? {
        get { return drawingBackground }
        set { drawingBackground = newValue }
    }
}

@frozen
nonisolated public struct _EnvironmentBackgroundStyleModifier<Style: ShapeStyle>: ViewModifier {
    @usableFromInline var style: Style
    public typealias Body = Never

    @usableFromInline
    init(style: Style) { self.style = style }

    public static func _makeViewInputs(modifier: _GraphValue<Self>, inputs: inout _ViewInputs) {
        inputs.environment.backgroundStyle = AnyShapeStyle(modifier.value.style)
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inside = inputs
        _makeViewInputs(modifier: modifier, inputs: &inside)
        return body(_Graph(), inside)
    }

    public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        var inside = inputs
        _makeViewInputs(modifier: modifier, inputs: &inside.inputs)
        return body(_Graph(), inside)
    }
}

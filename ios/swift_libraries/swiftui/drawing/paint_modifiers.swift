// Places paint in front of, behind, or inside a view's content.
//
// Used by foreground styles, backgrounds, and overlays.
// Uses the layout modifiers and the shared foreground settings.
//
// Main parts, in order: foreground settings, plain fills, and shaped fills.

import CoreGraphics

@frozen
nonisolated public struct _ForegroundColorModifier: ViewModifier {
    public var color: Color?
    public typealias Body = Never

    nonisolated public init(color: Color?) { self.color = color }

    public static func _makeViewInputs(modifier: _GraphValue<Self>, inputs: inout _ViewInputs) {
        inputs.environment.drawingForeground = modifier.value.color.map { [AnyShapeStyle($0)] } ?? []
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inputs = inputs
        _makeViewInputs(modifier: modifier, inputs: &inputs)
        return body(_Graph(), inputs)
    }
}

@frozen
nonisolated public struct _ForegroundStyleModifier<Style: ShapeStyle>: ViewModifier {
    public var style: Style
    public typealias Body = Never

    nonisolated public init(style: Style) {
        self.style = style
    }

    public static func _makeViewInputs(modifier: _GraphValue<Self>, inputs: inout _ViewInputs) {
        let value = modifier.value
        inputs.environment.drawingForeground = [AnyShapeStyle(value.style)]
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inputs = inputs
        _makeViewInputs(modifier: modifier, inputs: &inputs)
        return body(_Graph(), inputs)
    }
}

@frozen
nonisolated public struct _ForegroundStyleModifier2<Primary: ShapeStyle, Secondary: ShapeStyle>: ViewModifier {
    public var primary: Primary
    public var secondary: Secondary
    public typealias Body = Never

    nonisolated public init(primary: Primary, secondary: Secondary) {
        self.primary = primary
        self.secondary = secondary
    }

    public static func _makeViewInputs(modifier: _GraphValue<Self>, inputs: inout _ViewInputs) {
        let value = modifier.value
        inputs.environment.drawingForeground = [AnyShapeStyle(value.primary), AnyShapeStyle(value.secondary)]
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inputs = inputs
        _makeViewInputs(modifier: modifier, inputs: &inputs)
        return body(_Graph(), inputs)
    }
}

@frozen
nonisolated public struct _ForegroundStyleModifier3<Primary: ShapeStyle, Secondary: ShapeStyle,
Tertiary: ShapeStyle>: ViewModifier {
    public var primary: Primary
    public var secondary: Secondary
    public var tertiary: Tertiary
    public typealias Body = Never

    nonisolated public init(primary: Primary, secondary: Secondary, tertiary: Tertiary) {
        self.primary = primary
        self.secondary = secondary
        self.tertiary = tertiary
    }

    public static func _makeViewInputs(modifier: _GraphValue<Self>, inputs: inout _ViewInputs) {
        let value = modifier.value
        inputs.environment.drawingForeground = [
            AnyShapeStyle(value.primary), AnyShapeStyle(value.secondary), AnyShapeStyle(value.tertiary)
        ]
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inputs = inputs
        _makeViewInputs(modifier: modifier, inputs: &inputs)
        return body(_Graph(), inputs)
    }
}

@frozen
nonisolated public struct _BackgroundStyleModifier<Style: ShapeStyle>: ViewModifier {
    public var style: Style
    public var ignoresSafeAreaEdges: Edge.Set
    public typealias Body = Never

    nonisolated public init(style: Style, ignoresSafeAreaEdges: Edge.Set) {
        self.style = style
        self.ignoresSafeAreaEdges = ignoresSafeAreaEdges
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let paint = Rectangle().fill(value.style).ignoresSafeArea(edges: value.ignoresSafeAreaEdges)
        let side = _BackgroundModifier(background: paint, alignment: .center)
        return _BackgroundModifier._makeView(modifier: _GraphValue(side), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _BackgroundShapeModifier<Style: ShapeStyle, Bounds: Shape>: ViewModifier {
    public var style: Style
    public var shape: Bounds
    public var fillStyle: FillStyle
    public typealias Body = Never

    nonisolated public init(style: Style, shape: Bounds, fillStyle: FillStyle) {
        self.style = style
        self.shape = shape
        self.fillStyle = fillStyle
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let paint = _ShapeView(shape: value.shape, style: value.style, fillStyle: value.fillStyle)
        let side = _BackgroundModifier(background: paint, alignment: .center)
        return _BackgroundModifier._makeView(modifier: _GraphValue(side), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _OverlayStyleModifier<Style: ShapeStyle>: ViewModifier {
    public var style: Style
    public var ignoresSafeAreaEdges: Edge.Set
    public typealias Body = Never

    nonisolated public init(style: Style, ignoresSafeAreaEdges: Edge.Set) {
        self.style = style
        self.ignoresSafeAreaEdges = ignoresSafeAreaEdges
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let paint = Rectangle().fill(value.style).ignoresSafeArea(edges: value.ignoresSafeAreaEdges)
        let side = _OverlayModifier(overlay: paint, alignment: .center)
        return _OverlayModifier._makeView(modifier: _GraphValue(side), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _OverlayShapeModifier<Style: ShapeStyle, Bounds: Shape>: ViewModifier {
    public var style: Style
    public var shape: Bounds
    public var fillStyle: FillStyle
    public typealias Body = Never

    nonisolated public init(style: Style, shape: Bounds, fillStyle: FillStyle) {
        self.style = style
        self.shape = shape
        self.fillStyle = fillStyle
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let paint = _ShapeView(shape: value.shape, style: value.style, fillStyle: value.fillStyle)
        let side = _OverlayModifier(overlay: paint, alignment: .center)
        return _OverlayModifier._makeView(modifier: _GraphValue(side), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _InsettableBackgroundShapeModifier<Style: ShapeStyle, Bounds: InsettableShape>: ViewModifier {
    public var style: Style
    public var shape: Bounds
    public var fillStyle: FillStyle
    public typealias Body = Never

    nonisolated public init(style: Style, shape: Bounds, fillStyle: FillStyle) {
        self.style = style
        self.shape = shape
        self.fillStyle = fillStyle
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let paint = _ShapeView(shape: value.shape, style: value.style, fillStyle: value.fillStyle)
        let side = _BackgroundModifier(background: paint, alignment: .center)
        return _BackgroundModifier._makeView(modifier: _GraphValue(side), inputs: inputs, body: body)
    }
}

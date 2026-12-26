// Layers fills and strokes while keeping access to the original shape.
//
// Used by Shape and ShapeView drawing calls.
// Uses the same shape layers as plain fills and strokes.
//
// Main parts, in order: filled shape views, stroked shape views, and drawing calls.

import CoreGraphics

@frozen
nonisolated public struct FillShapeView<Content: Shape, Style: ShapeStyle, Background: View>: ShapeView {
    @usableFromInline
    typealias ViewType = ModifiedContent<_ShapeView<Content, Style>, _BackgroundModifier<Background>>
    @usableFromInline var view: ViewType
    public typealias Body = Never

    public var shape: Content {
        get { return view.content.shape }
        set { view.content.shape = newValue }
    }
    public var style: Style {
        get { return view.content.style }
        set { view.content.style = newValue }
    }
    public var background: Background {
        get { return view.modifier.background }
        set { view.modifier.background = newValue }
    }
    public var fillStyle: FillStyle {
        get { return view.content.fillStyle }
        set { view.content.fillStyle = newValue }
    }

    public init(shape: Content, style: Style, fillStyle: FillStyle, background: Background) {
        view = ViewType(
            content: _ShapeView(shape: shape, style: style, fillStyle: fillStyle),
            modifier: _BackgroundModifier(background: background, alignment: .center))
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return ViewType._makeView(view: view[\.view], inputs: inputs)
    }
}

@frozen
nonisolated public struct StrokeShapeView<Content: Shape, Style: ShapeStyle, Background: View>: ShapeView {
    @usableFromInline
    typealias ViewType = ModifiedContent<_ShapeView<_StrokedShape<Content>, Style>, _BackgroundModifier<Background>>
    @usableFromInline var view: ViewType
    public typealias Body = Never

    public var shape: Content {
        get { return view.content.shape.shape }
        set { view.content.shape.shape = newValue }
    }
    public var style: Style {
        get { return view.content.style }
        set { view.content.style = newValue }
    }
    public var background: Background {
        get { return view.modifier.background }
        set { view.modifier.background = newValue }
    }
    public var strokeStyle: StrokeStyle {
        get { return view.content.shape.style }
        set { view.content.shape.style = newValue }
    }
    public var isAntialiased: Bool {
        get { return view.content.fillStyle.isAntialiased }
        set { view.content.fillStyle.isAntialiased = newValue }
    }

    public init(shape: Content, style: Style, strokeStyle: StrokeStyle, isAntialiased: Bool, background: Background) {
        view = ViewType(
            content: _ShapeView(
                shape: _StrokedShape(shape: shape, style: strokeStyle), style: style,
                fillStyle: FillStyle(antialiased: isAntialiased)),
            modifier: _BackgroundModifier(background: background, alignment: .center))
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return ViewType._makeView(view: view[\.view], inputs: inputs)
    }
}

@frozen
nonisolated public struct StrokeBorderShapeView<Content: InsettableShape, Style: ShapeStyle, Background: View>:
    ShapeView
{
    @usableFromInline
    typealias ViewType = ModifiedContent<
        _ShapeView<_StrokedShape<Content.InsetShape>, Style>, _BackgroundModifier<Background>
    >
    public var shape: Content
    @usableFromInline var view: ViewType
    public typealias Body = Never

    public var style: Style {
        get { return view.content.style }
        set { view.content.style = newValue }
    }
    public var background: Background {
        get { return view.modifier.background }
        set { view.modifier.background = newValue }
    }
    public var strokeStyle: StrokeStyle {
        get { return view.content.shape.style }
        set { view.content.shape.style = newValue }
    }
    public var isAntialiased: Bool {
        get { return view.content.fillStyle.isAntialiased }
        set { view.content.fillStyle.isAntialiased = newValue }
    }

    public init(shape: Content, style: Style, strokeStyle: StrokeStyle, isAntialiased: Bool, background: Background) {
        self.shape = shape
        let inset = shape.inset(by: strokeStyle.lineWidth / 2)
        view = ViewType(
            content: _ShapeView(
                shape: _StrokedShape(shape: inset, style: strokeStyle), style: style,
                fillStyle: FillStyle(antialiased: isAntialiased)),
            modifier: _BackgroundModifier(background: background, alignment: .center))
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        var drawing = value.view
        drawing.content.shape.shape = value.shape.inset(by: value.strokeStyle.lineWidth / 2)
        return ViewType._makeView(view: _GraphValue(drawing), inputs: inputs)
    }
}

extension Shape {
    nonisolated public func stroke<Style: ShapeStyle>(
        _ style: Style, style strokeStyle: StrokeStyle, antialiased: Bool = true
    ) -> StrokeShapeView<Self, Style, EmptyView> {
        return StrokeShapeView(
            shape: self, style: style, strokeStyle: strokeStyle,
            isAntialiased: antialiased, background: EmptyView())
    }
    nonisolated public func stroke<Style: ShapeStyle>(
        _ style: Style, lineWidth: CGFloat = 1, antialiased: Bool = true
    ) -> StrokeShapeView<Self, Style, EmptyView> {
        return stroke(style, style: StrokeStyle(lineWidth: lineWidth), antialiased: antialiased)
    }
}

extension InsettableShape {
    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ style: Style = .foreground, style strokeStyle: StrokeStyle, antialiased: Bool = true
    ) -> StrokeBorderShapeView<Self, Style, EmptyView> {
        return StrokeBorderShapeView(
            shape: self, style: style, strokeStyle: strokeStyle,
            isAntialiased: antialiased, background: EmptyView())
    }
    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ style: Style = .foreground, lineWidth: CGFloat = 1, antialiased: Bool = true
    ) -> StrokeBorderShapeView<Self, Style, EmptyView> {
        return strokeBorder(style, style: StrokeStyle(lineWidth: lineWidth), antialiased: antialiased)
    }
}

extension ShapeView {
    nonisolated public func fill<Style: ShapeStyle>(
        _ content: Style = .foreground, style: FillStyle = FillStyle()
    ) -> FillShapeView<Content, Style, Self> {
        return FillShapeView(shape: shape, style: content, fillStyle: style, background: self)
    }

    nonisolated public func stroke<Style: ShapeStyle>(
        _ content: Style, style: StrokeStyle, antialiased: Bool = true
    ) -> StrokeShapeView<Content, Style, Self> {
        return StrokeShapeView(
            shape: shape, style: content, strokeStyle: style,
            isAntialiased: antialiased, background: self)
    }

    nonisolated public func stroke<Style: ShapeStyle>(
        _ content: Style, lineWidth: CGFloat = 1, antialiased: Bool = true
    ) -> StrokeShapeView<Content, Style, Self> {
        return stroke(content, style: StrokeStyle(lineWidth: lineWidth), antialiased: antialiased)
    }
}

extension ShapeView where Content: InsettableShape {
    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ content: Style = .foreground, style: StrokeStyle, antialiased: Bool = true
    ) -> StrokeBorderShapeView<Content, Style, Self> {
        return StrokeBorderShapeView(
            shape: shape, style: content, strokeStyle: style,
            isAntialiased: antialiased, background: self)
    }

    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ content: Style = .foreground, lineWidth: CGFloat = 1, antialiased: Bool = true
    ) -> StrokeBorderShapeView<Content, Style, Self> {
        return strokeBorder(content, style: StrokeStyle(lineWidth: lineWidth), antialiased: antialiased)
    }
}

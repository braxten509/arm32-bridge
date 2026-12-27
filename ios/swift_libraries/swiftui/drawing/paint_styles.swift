// Resolves named fills and changes how a base style is painted.
//
// Used by shape fills, gradients, and view modifiers.
// Uses the shared paint settings, UIKit colors, and image drawing.
//
// Main parts, in order: named colors, style changes, gradients, and tiled images.

import CoreGraphics
import UIKit

@frozen
public struct FillShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        _SystemShapeStyle.primaryFill._apply(to: &shape)
    }
}

public struct _SystemShapeStyle: ShapeStyle {
    let level: Int

    public static let primaryFill = Self(level: 0)
    public static let secondaryFill = Self(level: 1)
    public static let tertiaryFill = Self(level: 2)
    public static let quaternaryFill = Self(level: 3)

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let fills: [UIColor] = [.systemFill, .secondarySystemFill, .tertiarySystemFill, .quaternarySystemFill]
        Color(uiColor: fills[min(fills.count - 1, level + max(0, shape.level))])._apply(to: &shape)
    }

    nonisolated public static func _makeView<Outline: Shape>(
        view: _GraphValue<_ShapeView<Outline, Self>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeShapeDrawing(view, inputs)
    }
}

public struct SelectionShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { TintShapeStyle()._apply(to: &shape) }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { TintShapeStyle._apply(to: &type) }
}

@frozen
public struct _ImplicitShapeStyle: ShapeStyle {
    @usableFromInline init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { ForegroundStyle()._apply(to: &shape) }
}

@frozen
public struct HierarchicalShapeStyleModifier<Base: ShapeStyle>: ShapeStyle {
    @usableFromInline var base: Base
    @usableFromInline var level: Int

    @usableFromInline init(base: Base, level: Int) {
        self.base = base
        self.level = level
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let previous = shape.level
        shape.level += level
        base._apply(to: &shape)
        shape.level = previous
    }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { Base._apply(to: &type) }
}

@frozen
public struct _OpacityShapeStyle<Style: ShapeStyle>: ShapeStyle {
    public var style: Style
    public var opacity: Float

    public init(style: Style, opacity: Float) {
        self.style = style
        self.opacity = opacity
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        style._apply(to: &shape)
        shape.paint.opacity *= Double(opacity)
    }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { Style._apply(to: &type) }
}

@frozen
public struct _BlendModeShapeStyle<Style: ShapeStyle>: ShapeStyle {
    public var style: Style
    public var blendMode: BlendMode

    public init(style: Style, blendMode: BlendMode) {
        self.style = style
        self.blendMode = blendMode
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        style._apply(to: &shape)
        shape.paint.mode = blendMode
    }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { Style._apply(to: &type) }
}

@frozen
public struct _ShadowShapeStyle<Style: ShapeStyle>: ShapeStyle {
    @usableFromInline var style: Style
    @usableFromInline var shadowStyle: ShadowStyle

    @usableFromInline init(style: Style, shadowStyle: ShadowStyle) {
        self.style = style
        self.shadowStyle = shadowStyle
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        style._apply(to: &shape)
        var shadow = shadowStyle
        shadow.environment = shape.environment
        shape.paint.shadow = shadow
    }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { Style._apply(to: &type) }
}

@frozen
public struct _AnchoredShapeStyle<Style: ShapeStyle>: ShapeStyle, @unchecked Sendable {
    public var style: Style
    public var bounds: CGRect

    @usableFromInline init(style: Style, bounds: CGRect) {
        self.style = style
        self.bounds = bounds
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        style._apply(to: &shape)
        shape.paint.rectangle = bounds
    }
    public static func _apply(to type: inout _ShapeStyle_ShapeType) { Style._apply(to: &type) }
    nonisolated public static func _makeView<Outline: Shape>(
        view: _GraphValue<_ShapeView<Outline, Self>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeShapeDrawing(view, inputs)
    }
}

@frozen
public struct _AnyLinearGradient: ShapeStyle {
    @usableFromInline var gradient: AnyGradient
    @usableFromInline var startPoint: UnitPoint
    @usableFromInline var endPoint: UnitPoint

    @usableFromInline init(gradient: AnyGradient, startPoint: UnitPoint, endPoint: UnitPoint) {
        self.gradient = gradient
        self.startPoint = startPoint
        self.endPoint = endPoint
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, shape.environment)
        shape.paint.draw = { context, bounds in
            stops.linear(context, startPoint.point(in: bounds), endPoint.point(in: bounds))
        }
    }
}

@frozen
public struct ImagePaint: ShapeStyle, @unchecked Sendable {
    public var image: Image
    public var sourceRect: CGRect
    public var scale: CGFloat

    public init(image: Image, sourceRect: CGRect = CGRect(x: 0, y: 0, width: 1, height: 1), scale: CGFloat = 1) {
        self.image = image
        self.sourceRect = sourceRect
        self.scale = scale
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let environment = shape.environment
        shape.paint.draw = { context, bounds in
            guard scale.isFinite, scale > 0, let picture = onMain({ image.resolved(environment) }),
                let original = picture.cgImage
            else { return }
            let width = CGFloat(original.width)
            let height = CGFloat(original.height)
            let source = CGRect(sourceRect.left * width, sourceRect.top * height,
                                sourceRect.size.width * width, sourceRect.size.height * height)
            guard source.size.width > 0, source.size.height > 0, let cropped = original.cropping(to: source) else {
                return
            }
            let tileWidth = CGFloat(cropped.width) / picture.scale * scale
            let tileHeight = CGFloat(cropped.height) / picture.scale * scale
            context.saveGState()
            context.translateBy(x: bounds.left, y: bounds.top)
            context.scaleBy(x: 1, y: -1)
            context.draw(cropped, in: CGRect(0, -tileHeight, tileWidth, tileHeight), byTiling: true)
            context.restoreGState()
        }
    }
}

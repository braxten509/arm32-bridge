// Draws gradients that keep the color space chosen by their caller.
//
// Used by radial, elliptical, and angular shape fills.
// Uses the common gradient stops and Core Graphics drawing.
//
// Main parts, in order: radial, elliptical, and angular gradients.

import CoreGraphics

@frozen public struct _AnyRadialGradient: ShapeStyle {
    @usableFromInline var gradient: AnyGradient
    @usableFromInline var center: UnitPoint
    @usableFromInline var startRadius: CGFloat
    @usableFromInline var endRadius: CGFloat

    @usableFromInline init(
        gradient: AnyGradient, center: UnitPoint, startRadius: CGFloat, endRadius: CGFloat
    ) {
        self.gradient = gradient
        self.center = center
        self.startRadius = startRadius
        self.endRadius = endRadius
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, shape.environment)
        shape.paint.draw = { context, bounds in
            stops.radial(context, center.point(in: bounds), startRadius, endRadius)
        }
    }
}

@frozen public struct _AnyEllipticalGradient: ShapeStyle {
    @usableFromInline var gradient: AnyGradient
    @usableFromInline var center: UnitPoint
    @usableFromInline var startRadiusFraction: CGFloat
    @usableFromInline var endRadiusFraction: CGFloat

    @usableFromInline init(
        gradient: AnyGradient, center: UnitPoint = .center, startRadiusFraction: CGFloat, endRadiusFraction: CGFloat
    ) {
        self.gradient = gradient
        self.center = center
        self.startRadiusFraction = startRadiusFraction
        self.endRadiusFraction = endRadiusFraction
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, shape.environment)
        shape.paint.draw = { context, bounds in
            context.saveGState()
            context.translateBy(x: bounds.left, y: bounds.top)
            context.scaleBy(x: bounds.size.width, y: bounds.size.height)
            stops.radial(context, CGPoint(x: center.x, y: center.y), startRadiusFraction, endRadiusFraction)
            context.restoreGState()
        }
    }
}

@frozen public struct _AnyAngularGradient: ShapeStyle {
    @usableFromInline var gradient: AnyGradient
    @usableFromInline var center: UnitPoint
    @usableFromInline var startAngle: Angle
    @usableFromInline var endAngle: Angle

    @usableFromInline init(
        gradient: AnyGradient, center: UnitPoint, startAngle: Angle, endAngle: Angle
    ) {
        self.gradient = gradient
        self.center = center
        self.startAngle = startAngle
        self.endAngle = endAngle
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient.provider.gradient, gradient.provider.space, shape.environment)
        shape.paint.draw = { context, bounds in
            stops.angular(context, bounds, center.point(in: bounds), startAngle.radians, endAngle.radians)
        }
    }
}

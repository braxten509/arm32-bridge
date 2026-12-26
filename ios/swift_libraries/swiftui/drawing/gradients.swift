// Draws colors that change across a line, a radius, or an angle.
//
// Used by shape fills and the graphics context.
// Uses color stops and Core Graphics for interpolation and drawing.
//
// Main parts, in order: stops and color spaces, gradient paint, and gradient views.

import CoreGraphics
import Darwin
import Foundation

@frozen
public struct Gradient: Hashable, Sendable {
    @frozen
    public struct Stop: Hashable, Sendable {
        public var color: Color
        public var location: CGFloat
        public init(color: Color, location: CGFloat) { (self.color, self.location) = (color, location) }
    }

    public struct ColorSpace: Hashable, Sendable {
        let usesDevice: Bool
        public static let device = ColorSpace(usesDevice: true)
        public static let perceptual = ColorSpace(usesDevice: false)
    }

    public var stops: [Stop]
    public init(stops: [Stop]) { self.stops = stops }
    public init(colors: [Color]) {
        let intervals = CGFloat(max(1, colors.count - 1))
        self.stops = colors.enumerated().map { Stop(color: $0.element, location: CGFloat($0.offset) / intervals) }
    }
    public func colorSpace(_ space: ColorSpace) -> AnyGradient { return AnyGradient(self, space) }
}

@usableFromInline
final class AnyGradientBox: @unchecked Sendable {
    let gradient: Gradient
    let space: Gradient.ColorSpace
    init(_ gradient: Gradient, _ space: Gradient.ColorSpace) { (self.gradient, self.space) = (gradient, space) }
}

@frozen
public struct AnyGradient: Hashable, ShapeStyle {
    var provider: AnyGradientBox
    public init(_ gradient: Gradient) { self.init(gradient, .device) }
    init(_ gradient: Gradient, _ space: Gradient.ColorSpace) { provider = AnyGradientBox(gradient, space) }
    public func colorSpace(_ space: Gradient.ColorSpace) -> Self { return Self(provider.gradient, space) }
    public static func == (first: Self, second: Self) -> Bool {
        return first.provider.gradient == second.provider.gradient && first.provider.space == second.provider.space
    }
    public func hash(into hasher: inout Hasher) {
        hasher.combine(provider.gradient)
        hasher.combine(provider.space)
    }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let stops = GradientStops(provider.gradient, provider.space, target.environment)
        target.paint.draw = { context, bounds in
            stops.linear(context, UnitPoint.top.point(in: bounds), UnitPoint.bottom.point(in: bounds))
        }
    }
}

extension Gradient: ShapeStyle {
    public func _apply(to target: inout _ShapeStyle_Shape) { AnyGradient(self)._apply(to: &target) }
}

struct GradientStops {
    let stops: [(CGFloat, Color.Resolved)]
    let space: Gradient.ColorSpace

    init(_ gradient: Gradient, _ space: Gradient.ColorSpace = .device, _ environment: EnvironmentValues) {
        self.space = space
        stops = gradient.stops.enumerated().filter { $0.element.location.isFinite }.sorted {
            if $0.element.location == $1.element.location { return $0.offset < $1.offset }
            return $0.element.location < $1.element.location
        }.map { (min(1, max(0, $0.element.location)), $0.element.color.resolve(in: environment)) }
    }

    private init(stops: [(CGFloat, Color.Resolved)], space: Gradient.ColorSpace) {
        self.stops = stops
        self.space = space
    }

    func repeating(from start: Int, to end: Int, mirror: Bool) -> Self {
        guard end > start else { return self }
        let intervals = CGFloat(end - start)
        let samples = (start..<end).flatMap { index -> [(CGFloat, Color.Resolved)] in
            let offset = CGFloat(index - start)
            if mirror && !index.isMultiple(of: 2) {
                return stops.reversed().map { ((offset + 1 - $0.0) / intervals, $0.1) }
            }
            return stops.map { ((offset + $0.0) / intervals, $0.1) }
        }
        return Self(stops: samples, space: space)
    }

    func color(at fraction: CGFloat) -> Color.Resolved {
        guard let first = stops.first, let last = stops.last else { return .init(light: 0, 0, 0, 0) }
        if fraction < first.0 { return first.1 }
        for (left, right) in zip(stops, stops.dropFirst()) where fraction < right.0 {
            let amount = Float((fraction - left.0) / (right.0 - left.0))
            return blendColor(left.1, right.1, amount, space)
        }
        return last.1
    }

    private var coreGradient: CGGradient? {
        guard stops.count > 1 else { return nil }
        let samples: [(CGFloat, Color.Resolved)]
        if space.usesDevice {
            samples = stops
        } else {
            samples =
                zip(stops, stops.dropFirst()).flatMap { left, right -> [(CGFloat, Color.Resolved)] in
                    if left.0 == right.0 { return [left, right] }
                    return (0..<16).map { index in
                        let fraction = Float(index) / 16
                        let location = left.0 + (right.0 - left.0) * CGFloat(fraction)
                        return (location, blendColor(left.1, right.1, fraction, space))
                    }
                } + Array(stops.suffix(1))
        }
        return CGGradient(
            colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: samples.map { $0.1.cgColor } as CFArray,
            locations: samples.map { $0.0 })
    }

    func linear(_ context: CGContext, _ start: CGPoint, _ end: CGPoint) {
        guard let gradient = coreGradient, start != end else { solid(context); return }
        context.drawLinearGradient(
            gradient, start: start, end: end,
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }

    func radial(
        _ context: CGContext, _ center: CGPoint, _ start: CGFloat, _ end: CGFloat, endCenter: CGPoint? = nil
    ) {
        let last = endCenter ?? center
        guard let gradient = coreGradient, start != end || center != last else { solid(context); return }
        context.drawRadialGradient(
            gradient, startCenter: center, startRadius: max(0, start), endCenter: last, endRadius: max(0, end),
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }

    func angular(_ context: CGContext, _ bounds: CGRect, _ center: CGPoint, _ start: Double, _ end: Double) {
        guard start.isFinite, end.isFinite else { return }
        let turn = 2 * Double.pi
        let span = end - start
        let radius =
            max(
                pathDistance(center, CGPoint(x: bounds.left, y: bounds.top)),
                pathDistance(center, CGPoint(x: bounds.right, y: bounds.top)),
                pathDistance(center, CGPoint(x: bounds.left, y: bounds.bottom)),
                pathDistance(center, CGPoint(x: bounds.right, y: bounds.bottom))) + 1
        let count = 720
        let step = turn / Double(count)
        let direction = span < 0 ? -1.0 : 1.0
        let beginning = start.truncatingRemainder(dividingBy: turn)
        context.setShouldAntialias(false)
        for index in 0..<count {
            let offset = step * Double(index)
            let middle = offset + step / 2
            let length = abs(span)
            let fraction: Double
            if length == 0 {
                fraction = middle < .pi ? 1 : 0
            } else if middle < length {
                fraction = middle / length
            } else {
                fraction = middle < (length + turn) / 2 ? 1 : 0
            }
            let angle = beginning + offset * direction
            let wedge = CGMutablePath()
            wedge.move(to: center)
            wedge.addRelativeArc(
                center: center, radius: radius, startAngle: CGFloat(angle),
                delta: CGFloat(step * direction))
            wedge.closeSubpath()
            context.setFillColor(color(at: CGFloat(fraction)).cgColor)
            context.addPath(wedge)
            context.fillPath()
        }
    }

    private func solid(_ context: CGContext) {
        guard let color = stops.last?.1 else { return }
        context.setFillColor(color.cgColor)
        context.fill(context.boundingBoxOfClipPath)
    }
}

@frozen
nonisolated public struct LinearGradient: ShapeStyle, View {
    var gradient: Gradient
    var startPoint: UnitPoint
    var endPoint: UnitPoint
    public init(gradient: Gradient, startPoint: UnitPoint, endPoint: UnitPoint) {
        (self.gradient, self.startPoint, self.endPoint) = (gradient, startPoint, endPoint)
    }
    public init(colors: [Color], startPoint: UnitPoint, endPoint: UnitPoint) {
        self.init(gradient: Gradient(colors: colors), startPoint: startPoint, endPoint: endPoint)
    }
    public init(stops: [Gradient.Stop], startPoint: UnitPoint, endPoint: UnitPoint) {
        self.init(gradient: Gradient(stops: stops), startPoint: startPoint, endPoint: endPoint)
    }
    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient, .device, target.environment)
        target.paint.draw = { context, bounds in
            stops.linear(context, startPoint.point(in: bounds), endPoint.point(in: bounds))
        }
    }
}

@frozen
nonisolated public struct RadialGradient: ShapeStyle, View {
    var gradient: Gradient
    package var center: UnitPoint
    var startRadius: CGFloat
    var endRadius: CGFloat
    public init(gradient: Gradient, center: UnitPoint, startRadius: CGFloat, endRadius: CGFloat) {
        (self.gradient, self.center, self.startRadius, self.endRadius) = (gradient, center, startRadius, endRadius)
    }
    public init(colors: [Color], center: UnitPoint, startRadius: CGFloat, endRadius: CGFloat) {
        self.init(gradient: Gradient(colors: colors), center: center, startRadius: startRadius, endRadius: endRadius)
    }
    public init(stops: [Gradient.Stop], center: UnitPoint, startRadius: CGFloat, endRadius: CGFloat) {
        self.init(gradient: Gradient(stops: stops), center: center, startRadius: startRadius, endRadius: endRadius)
    }
    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient, .device, target.environment)
        target.paint.draw = { context, bounds in
            stops.radial(context, center.point(in: bounds), startRadius, endRadius)
        }
    }
}

@frozen
nonisolated public struct EllipticalGradient: ShapeStyle, View {
    var gradient: Gradient
    package var center: UnitPoint
    var startRadiusFraction: CGFloat
    var endRadiusFraction: CGFloat
    public init(
        gradient: Gradient, center: UnitPoint = .center, startRadiusFraction: CGFloat = 0,
        endRadiusFraction: CGFloat = 0.5
    ) {
        (self.gradient, self.center) = (gradient, center)
        (self.startRadiusFraction, self.endRadiusFraction) = (startRadiusFraction, endRadiusFraction)
    }
    public init(
        colors: [Color], center: UnitPoint = .center, startRadiusFraction: CGFloat = 0, endRadiusFraction: CGFloat = 0.5
    ) {
        self.init(
            gradient: Gradient(colors: colors), center: center,
            startRadiusFraction: startRadiusFraction, endRadiusFraction: endRadiusFraction)
    }
    public init(
        stops: [Gradient.Stop], center: UnitPoint = .center, startRadiusFraction: CGFloat = 0,
        endRadiusFraction: CGFloat = 0.5
    ) {
        self.init(
            gradient: Gradient(stops: stops), center: center,
            startRadiusFraction: startRadiusFraction, endRadiusFraction: endRadiusFraction)
    }
    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient, .device, target.environment)
        target.paint.draw = { context, bounds in
            context.saveGState()
            context.translateBy(x: bounds.left, y: bounds.top)
            context.scaleBy(x: bounds.size.width, y: bounds.size.height)
            stops.radial(context, CGPoint(x: center.x, y: center.y), startRadiusFraction, endRadiusFraction)
            context.restoreGState()
        }
    }
}

@frozen
nonisolated public struct AngularGradient: ShapeStyle, View {
    var gradient: Gradient
    package var center: UnitPoint
    var startAngle: Angle
    var endAngle: Angle
    public init(gradient: Gradient, center: UnitPoint, startAngle: Angle = .zero, endAngle: Angle = .zero) {
        (self.gradient, self.center, self.startAngle, self.endAngle) = (gradient, center, startAngle, endAngle)
    }
    public init(gradient: Gradient, center: UnitPoint, angle: Angle = .zero) {
        self.init(gradient: gradient, center: center, startAngle: angle, endAngle: .radians(angle.radians + 2 * .pi))
    }
    public init(colors: [Color], center: UnitPoint, startAngle: Angle, endAngle: Angle) {
        self.init(gradient: Gradient(colors: colors), center: center, startAngle: startAngle, endAngle: endAngle)
    }
    public init(stops: [Gradient.Stop], center: UnitPoint, startAngle: Angle, endAngle: Angle) {
        self.init(gradient: Gradient(stops: stops), center: center, startAngle: startAngle, endAngle: endAngle)
    }
    public init(colors: [Color], center: UnitPoint, angle: Angle = .zero) {
        self.init(gradient: Gradient(colors: colors), center: center, angle: angle)
    }
    public init(stops: [Gradient.Stop], center: UnitPoint, angle: Angle = .zero) {
        self.init(gradient: Gradient(stops: stops), center: center, angle: angle)
    }
    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let stops = GradientStops(gradient, .device, target.environment)
        target.paint.draw = { context, bounds in
            stops.angular(context, bounds, center.point(in: bounds), startAngle.radians, endAngle.radians)
        }
    }
}

extension ShapeStyle where Self == LinearGradient {
    public static func linearGradient(_ gradient: Gradient, startPoint: UnitPoint, endPoint: UnitPoint) -> Self {
        return Self(gradient: gradient, startPoint: startPoint, endPoint: endPoint)
    }
    public static func linearGradient(colors: [Color], startPoint: UnitPoint, endPoint: UnitPoint) -> Self {
        return Self(colors: colors, startPoint: startPoint, endPoint: endPoint)
    }
    public static func linearGradient(stops: [Gradient.Stop], startPoint: UnitPoint, endPoint: UnitPoint) -> Self {
        return Self(stops: stops, startPoint: startPoint, endPoint: endPoint)
    }
}

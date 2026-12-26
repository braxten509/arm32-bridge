// Draws a grid of color patches whose edges can bend.
//
// Used by mesh gradient views and canvas shading.
// Uses color interpolation and Core Graphics paths.
//
// Main parts, in order: the mesh values, their drawing style, and the curved patches.

import CoreGraphics

nonisolated public struct MeshGradient: ShapeStyle, View, Equatable {
    public enum Locations: Equatable, Sendable {
        case points([SIMD2<Float>])
        case bezierPoints([BezierPoint])
    }
    public enum Colors: Equatable, Sendable {
        case colors([Color])
        case resolvedColors([Color.Resolved])
    }

    @frozen
    public struct BezierPoint: Equatable, Sendable {
        public var position: SIMD2<Float>
        public var leadingControlPoint: SIMD2<Float>
        public var topControlPoint: SIMD2<Float>
        public var trailingControlPoint: SIMD2<Float>
        public var bottomControlPoint: SIMD2<Float>

        public init(
            position: SIMD2<Float>, leadingControlPoint: SIMD2<Float>, topControlPoint: SIMD2<Float>,
            trailingControlPoint: SIMD2<Float>, bottomControlPoint: SIMD2<Float>
        ) {
            self.position = position
            (self.leadingControlPoint, self.topControlPoint) = (leadingControlPoint, topControlPoint)
            (self.trailingControlPoint, self.bottomControlPoint) = (trailingControlPoint, bottomControlPoint)
        }
    }

    public var width: Int
    public var height: Int
    public var locations: Locations
    public var colors: Colors
    public var background: Color
    public var smoothsColors: Bool
    public var colorSpace: Gradient.ColorSpace

    public init(
        width: Int, height: Int, locations: Locations, colors: Colors, background: Color = .clear,
        smoothsColors: Bool = true, colorSpace: Gradient.ColorSpace = .device
    ) {
        (self.width, self.height, self.locations, self.colors) = (width, height, locations, colors)
        (self.background, self.smoothsColors, self.colorSpace) = (background, smoothsColors, colorSpace)
    }

    public init(
        width: Int, height: Int, points: [SIMD2<Float>], colors: [Color], background: Color = .clear,
        smoothsColors: Bool = true, colorSpace: Gradient.ColorSpace = .device
    ) {
        self.init(
            width: width, height: height, locations: .points(points), colors: .colors(colors),
            background: background, smoothsColors: smoothsColors, colorSpace: colorSpace)
    }

    public init(
        width: Int, height: Int, bezierPoints: [BezierPoint], colors: [Color], background: Color = .clear,
        smoothsColors: Bool = true, colorSpace: Gradient.ColorSpace = .device
    ) {
        self.init(
            width: width, height: height, locations: .bezierPoints(bezierPoints), colors: .colors(colors),
            background: background, smoothsColors: smoothsColors, colorSpace: colorSpace)
    }

    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
    public func _apply(to target: inout _ShapeStyle_Shape) {
        let melted: [Color.Resolved]
        let base = background.resolve(in: target.environment)
        switch colors {
        case let .colors(colors): melted = colors.map { $0.resolve(in: target.environment) }
        case let .resolvedColors(colors): melted = colors
        }
        target.paint.draw = { context, bounds in
            context.setFillColor(base.cgColor)
            context.fill(bounds)
            let (count, overflow) = width.multipliedReportingOverflow(by: height)
            guard width >= 2, height >= 2, !overflow, melted.count == count else { return }
            let vertices = meshVertices()
            guard vertices.count == count else { return }
            context.setShouldAntialias(false)
            for row in 0..<(height - 1) {
                for column in 0..<(width - 1) {
                    let top = row * width + column
                    let bottom = top + width
                    let patch = MeshPatch(
                        topLeft: vertices[top], topRight: vertices[top + 1],
                        bottomLeft: vertices[bottom], bottomRight: vertices[bottom + 1])
                    patch.draw(
                        context, bounds, [melted[top], melted[top + 1], melted[bottom], melted[bottom + 1]],
                        smoothsColors, colorSpace)
                }
            }
        }
    }

    private func meshVertices() -> [BezierPoint] {
        switch locations {
        case let .bezierPoints(vertices): return vertices
        case let .points(points):
            guard points.count == width * height else { return [] }
            return points.indices.map { index in
                let point = points[index]
                let column = index % width
                let row = index / width
                let left = points[column == 0 ? index : index - 1]
                let right = points[column == width - 1 ? index : index + 1]
                let above = points[row == 0 ? index : index - width]
                let below = points[row == height - 1 ? index : index + width]
                let horizontal = (right - left) / (column == 0 || column == width - 1 ? 3 : 6)
                let vertical = (below - above) / (row == 0 || row == height - 1 ? 3 : 6)
                return BezierPoint(
                    position: point, leadingControlPoint: point - horizontal, topControlPoint: point - vertical,
                    trailingControlPoint: point + horizontal, bottomControlPoint: point + vertical)
            }
        }
    }
}

private struct MeshPatch {
    let topLeft: MeshGradient.BezierPoint
    let topRight: MeshGradient.BezierPoint
    let bottomLeft: MeshGradient.BezierPoint
    let bottomRight: MeshGradient.BezierPoint

    private func mix(_ first: SIMD2<Float>, _ second: SIMD2<Float>, _ amount: Float) -> SIMD2<Float> {
        return first + (second - first) * amount
    }

    private func cubic(
        _ first: SIMD2<Float>, _ control: SIMD2<Float>, _ other: SIMD2<Float>, _ last: SIMD2<Float>, _ amount: Float
    ) -> SIMD2<Float> {
        let left = mix(first, control, amount)
        let middle = mix(control, other, amount)
        let right = mix(other, last, amount)
        return mix(mix(left, middle, amount), mix(middle, right, amount), amount)
    }

    private func point(_ horizontal: Float, _ vertical: Float, in bounds: CGRect) -> CGPoint {
        let top = cubic(
            topLeft.position, topLeft.trailingControlPoint, topRight.leadingControlPoint,
            topRight.position, horizontal)
        let bottom = cubic(
            bottomLeft.position, bottomLeft.trailingControlPoint, bottomRight.leadingControlPoint,
            bottomRight.position, horizontal)
        let left = cubic(
            topLeft.position, topLeft.bottomControlPoint, bottomLeft.topControlPoint,
            bottomLeft.position, vertical)
        let right = cubic(
            topRight.position, topRight.bottomControlPoint, bottomRight.topControlPoint,
            bottomRight.position, vertical)
        let flatTop = mix(topLeft.position, topRight.position, horizontal)
        let flatBottom = mix(bottomLeft.position, bottomRight.position, horizontal)
        let point = mix(top, bottom, vertical) + mix(left, right, horizontal) - mix(flatTop, flatBottom, vertical)
        return CGPoint(
            x: bounds.left + bounds.size.width * CGFloat(point.x),
            y: bounds.top + bounds.size.height * CGFloat(point.y))
    }

    func draw(
        _ context: CGContext, _ bounds: CGRect, _ colors: [Color.Resolved], _ smooth: Bool,
        _ space: Gradient.ColorSpace
    ) {
        let subdivisions = 32
        let step = 1 / Float(subdivisions)
        func weight(_ fraction: Float) -> Float {
            return smooth ? fraction * fraction * (3 - 2 * fraction) : fraction
        }
        for row in 0..<subdivisions {
            let top = Float(row) * step
            let bottom = top + step
            for column in 0..<subdivisions {
                let left = Float(column) * step
                let right = left + step
                let horizontal = weight(left + step / 2)
                let vertical = weight(top + step / 2)
                let upper = blendColor(colors[0], colors[1], horizontal, space)
                let lower = blendColor(colors[2], colors[3], horizontal, space)
                let color = blendColor(upper, lower, vertical, space)
                context.beginPath()
                context.move(to: point(left, top, in: bounds))
                context.addLine(to: point(right, top, in: bounds))
                context.addLine(to: point(right, bottom, in: bounds))
                context.addLine(to: point(left, bottom, in: bounds))
                context.closePath()
                context.setFillColor(color.cgColor)
                context.fillPath()
            }
        }
    }
}

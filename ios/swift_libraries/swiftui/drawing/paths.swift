// Stores outlines and lets programs build, read and transform them.
//
// Used by shapes, clipping and drawing contexts.
// Uses Core Graphics to keep exact curves and preserve copies.
//
// Main parts, in order: fill and stroke settings, outline storage, and outline editing.

import CoreGraphics

@frozen
public struct FillStyle: Equatable, Sendable {
    public var isEOFilled: Bool
    public var isAntialiased: Bool

    public init(eoFill: Bool = false, antialiased: Bool = true) {
        (isEOFilled, isAntialiased) = (eoFill, antialiased)
    }
}

@frozen
public struct StrokeStyle: Equatable, Animatable, Sendable {
    public var lineWidth: CGFloat
    public var lineCap: CGLineCap
    public var lineJoin: CGLineJoin
    public var miterLimit: CGFloat
    public var dash: [CGFloat]
    public var dashPhase: CGFloat

    public init(
        lineWidth: CGFloat = 1, lineCap: CGLineCap = .butt, lineJoin: CGLineJoin = .miter,
        miterLimit: CGFloat = 10, dash: [CGFloat] = [], dashPhase: CGFloat = 0
    ) {
        (self.lineWidth, self.lineCap, self.lineJoin) = (lineWidth, lineCap, lineJoin)
        (self.miterLimit, self.dash, self.dashPhase) = (miterLimit, dash, dashPhase)
    }

    public typealias AnimatableData = AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>>
    public var animatableData: AnimatableData {
        get { return .init(lineWidth, .init(miterLimit, dashPhase)) }
        set { (lineWidth, miterLimit, dashPhase) = (newValue.first, newValue.second.first, newValue.second.second) }
    }

    func outline(_ path: CGPath) -> CGPath {
        guard lineWidth > 0, lineWidth.isFinite else { return CGMutablePath() }
        var path = path
        if dash.contains(where: { $0 > 0 }) && dash.allSatisfy({ $0 >= 0 && $0.isFinite }) {
            path = path.copy(dashingWithPhase: dashPhase, lengths: dash)
        }
        return path.copy(strokingWithWidth: lineWidth, lineCap: lineCap, lineJoin: lineJoin, miterLimit: miterLimit)
    }
}

@usableFromInline
package struct FixedRoundedRect: Equatable {
    let rect: CGRect
    let corners: CornerSizes
    let style: RoundedCornerStyle

    @usableFromInline
    package static func == (first: Self, second: Self) -> Bool {
        return first.rect == second.rect && first.corners == second.corners && first.style == second.style
    }
}

@usableFromInline
package struct StrokedPath: Equatable {
    let path: Path
    let style: StrokeStyle

    public init(path: Path, style: StrokeStyle) { (self.path, self.style) = (path, style) }

    @usableFromInline
    package static func == (first: Self, second: Self) -> Bool {
        return first.path == second.path && first.style == second.style
    }
}

@usableFromInline
package struct TrimmedPath: Equatable {
    let path: Path
    let start: CGFloat
    let end: CGFloat

    @usableFromInline
    package static func == (first: Self, second: Self) -> Bool {
        return first.path == second.path && first.start == second.start && first.end == second.end
    }
}

@frozen
public struct Path: Equatable, LosslessStringConvertible, @unchecked Sendable {
    @usableFromInline
    package final class PathBox: Equatable {
        let path: CGPath
        init(_ path: CGPath) { self.path = path }

        @usableFromInline
        package static func == (first: PathBox, second: PathBox) -> Bool {
            return first.path == second.path || pathElements(first.path) == pathElements(second.path)
        }
    }

    @usableFromInline
    @frozen
    package enum Storage: Equatable {
        case empty
        case rect(CGRect)
        case ellipse(CGRect)
        indirect case roundedRect(FixedRoundedRect)
        indirect case stroked(StrokedPath)
        indirect case trimmed(TrimmedPath)
        case path(PathBox)

        @usableFromInline
        package static func == (first: Storage, second: Storage) -> Bool {
            switch (first, second) {
            case (.empty, .empty): return true
            case let (.rect(first), .rect(second)), let (.ellipse(first), .ellipse(second)): return first == second
            case let (.roundedRect(first), .roundedRect(second)): return first == second
            case let (.stroked(first), .stroked(second)): return first == second
            case let (.trimmed(first), .trimmed(second)): return first == second
            case let (.path(first), .path(second)): return first == second
            default: return false
            }
        }
    }

    package var storage: Storage

    public init() { storage = .empty }
    public init(_ path: CGPath) { storage = .path(PathBox(path.copy() ?? path)) }
    public init(_ path: CGMutablePath) { self.init(path as CGPath) }
    public init(_ rect: CGRect) { storage = .rect(rect) }
    public init(ellipseIn rect: CGRect) { storage = .ellipse(rect) }
    public init(_ callback: (inout Path) -> Void) { self.init(); callback(&self) }

    public init(roundedRect rect: CGRect, cornerSize: CGSize, style: RoundedCornerStyle = .continuous) {
        storage = .roundedRect(FixedRoundedRect(rect: rect, corners: CornerSizes(cornerSize), style: style))
    }

    public init(roundedRect rect: CGRect, cornerRadius: CGFloat, style: RoundedCornerStyle = .continuous) {
        self.init(roundedRect: rect, cornerSize: CGSize(width: cornerRadius, height: cornerRadius), style: style)
    }

    public init(roundedRect rect: CGRect, cornerRadii: RectangleCornerRadii, style: RoundedCornerStyle = .continuous) {
        storage = .roundedRect(FixedRoundedRect(rect: rect, corners: CornerSizes(cornerRadii), style: style))
    }

    public var cgPath: CGPath {
        switch storage {
        case .empty: return CGMutablePath()
        case let .rect(rect): return CGPath(rect: rect, transform: nil)
        case let .ellipse(rect): return CGPath(ellipseIn: rect, transform: nil)
        case let .roundedRect(shape): return shape.corners.outline(shape.rect, shape.style)
        case let .stroked(stroke): return stroke.style.outline(stroke.path.cgPath)
        case let .trimmed(trim): return trimmedOutline(trim.path, trim.start, trim.end)
        case let .path(box): return box.path
        }
    }

    public var isEmpty: Bool { return cgPath.isEmpty }
    public var boundingRect: CGRect { return cgPath.boundingBoxOfPath }
    public var currentPoint: CGPoint? {
        let path = cgPath
        return path.isEmpty ? nil : path.currentPoint
    }

    public func contains(_ point: CGPoint, eoFill: Bool = false) -> Bool {
        return cgPath.contains(point, using: eoFill ? .evenOdd : .winding)
    }

    public static func == (first: Path, second: Path) -> Bool {
        return first.storage == second.storage
    }

    @frozen
    public enum Element: Equatable, Sendable {
        case move(to: CGPoint)
        case line(to: CGPoint)
        case quadCurve(to: CGPoint, control: CGPoint)
        case curve(to: CGPoint, control1: CGPoint, control2: CGPoint)
        case closeSubpath
    }

    public func forEach(_ body: (Element) -> Void) {
        withoutActuallyEscaping(body) { visit in
            cgPath.applyWithBlock { element in
                let part = element.pointee
                let points = part.points
                switch part.type {
                case .moveToPoint: visit(.move(to: points[0]))
                case .addLineToPoint: visit(.line(to: points[0]))
                case .addQuadCurveToPoint: visit(.quadCurve(to: points[1], control: points[0]))
                case .addCurveToPoint: visit(.curve(to: points[2], control1: points[0], control2: points[1]))
                case .closeSubpath: visit(.closeSubpath)
                @unknown default: break
                }
            }
        }
    }

    public func strokedPath(_ style: StrokeStyle) -> Path {
        var result = Path()
        result.storage = .stroked(StrokedPath(path: self, style: style))
        return result
    }

    public func trimmedPath(from: CGFloat, to: CGFloat) -> Path {
        var result = Path()
        result.storage = .trimmed(TrimmedPath(path: self, start: from, end: to))
        return result
    }

    private mutating func edit(_ change: (CGMutablePath) -> Void) {
        let path = cgPath.mutableCopy() ?? CGMutablePath()
        change(path)
        storage = .path(PathBox(path))
    }

    public mutating func move(to end: CGPoint) { edit { $0.move(to: end) } }
    public mutating func addLine(to end: CGPoint) { edit { $0.addLine(to: end) } }
    public mutating func addQuadCurve(to end: CGPoint, control: CGPoint) {
        edit { $0.addQuadCurve(to: end, control: control) }
    }
    public mutating func addCurve(to end: CGPoint, control1: CGPoint, control2: CGPoint) {
        edit { $0.addCurve(to: end, control1: control1, control2: control2) }
    }
    public mutating func closeSubpath() { edit { $0.closeSubpath() } }

    public mutating func addRect(_ rect: CGRect, transform: CGAffineTransform = .identity) {
        edit { $0.addRect(rect, transform: transform) }
    }
    public mutating func addRects(_ rects: [CGRect], transform: CGAffineTransform = .identity) {
        edit { $0.addRects(rects, transform: transform) }
    }
    public mutating func addLines(_ lines: [CGPoint]) { edit { $0.addLines(between: lines) } }
    public mutating func addEllipse(in rect: CGRect, transform: CGAffineTransform = .identity) {
        edit { $0.addEllipse(in: rect, transform: transform) }
    }
    public mutating func addRoundedRect(
        in rect: CGRect, cornerSize: CGSize, style: RoundedCornerStyle = .continuous,
        transform: CGAffineTransform = .identity
    ) {
        addPath(Path(roundedRect: rect, cornerSize: cornerSize, style: style), transform: transform)
    }
    public mutating func addRoundedRect(
        in rect: CGRect, cornerRadii: RectangleCornerRadii, style: RoundedCornerStyle = .continuous,
        transform: CGAffineTransform = .identity
    ) {
        addPath(Path(roundedRect: rect, cornerRadii: cornerRadii, style: style), transform: transform)
    }
    public mutating func addRelativeArc(
        center: CGPoint, radius: CGFloat, startAngle: Angle, delta: Angle, transform: CGAffineTransform = .identity
    ) {
        edit {
            $0.addRelativeArc(
                center: center, radius: radius, startAngle: CGFloat(startAngle.radians), delta: CGFloat(delta.radians),
                transform: transform)
        }
    }
    public mutating func addArc(
        center: CGPoint, radius: CGFloat, startAngle: Angle, endAngle: Angle, clockwise: Bool,
        transform: CGAffineTransform = .identity
    ) {
        edit {
            $0.addArc(
                center: center, radius: radius, startAngle: CGFloat(startAngle.radians),
                endAngle: CGFloat(endAngle.radians), clockwise: clockwise, transform: transform)
        }
    }
    public mutating func addArc(
        tangent1End: CGPoint, tangent2End: CGPoint, radius: CGFloat, transform: CGAffineTransform = .identity
    ) {
        edit { $0.addArc(tangent1End: tangent1End, tangent2End: tangent2End, radius: radius, transform: transform) }
    }
    public mutating func addPath(_ path: Path, transform: CGAffineTransform = .identity) {
        edit { $0.addPath(path.cgPath, transform: transform) }
    }

    public func applying(_ transform: CGAffineTransform) -> Path {
        var matrix = transform
        let path = cgPath
        return Path(path.copy(using: &matrix) ?? path)
    }
    public func offsetBy(dx: CGFloat, dy: CGFloat) -> Path {
        return applying(CGAffineTransform(moving: dx, dy))
    }
}

private func pathElements(_ path: CGPath) -> [Path.Element] {
    var elements: [Path.Element] = []
    path.applyWithBlock { element in
        let part = element.pointee
        let points = part.points
        switch part.type {
        case .moveToPoint: elements.append(.move(to: points[0]))
        case .addLineToPoint: elements.append(.line(to: points[0]))
        case .addQuadCurveToPoint: elements.append(.quadCurve(to: points[1], control: points[0]))
        case .addCurveToPoint: elements.append(.curve(to: points[2], control1: points[0], control2: points[1]))
        case .closeSubpath: elements.append(.closeSubpath)
        @unknown default: break
        }
    }
    return elements
}

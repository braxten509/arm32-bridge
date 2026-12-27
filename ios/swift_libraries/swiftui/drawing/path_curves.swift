// Measures and cuts the curves in an outline.
//
// Used by trimmed paths and outline set operations.
// Uses Path's list of drawing commands.
//
// Main parts, in order: curve math, subpaths, and trimming.

import CoreGraphics

private let trimFlatnessTolerance: CGFloat = 0.05
private let trimMaximumDepth = 12
private let quadraticElevationRatio: CGFloat = 2.0 / 3.0

struct CurveSegment {
    let start: CGFloat
    let end: CGFloat
    let length: CGFloat
}

func pathMix(_ first: CGPoint, _ second: CGPoint, _ amount: CGFloat) -> CGPoint {
    return CGPoint(x: first.x + (second.x - first.x) * amount, y: first.y + (second.y - first.y) * amount)
}

func pathDistance(_ first: CGPoint, _ second: CGPoint) -> CGFloat {
    let horizontal = second.x - first.x
    let vertical = second.y - first.y
    return (horizontal * horizontal + vertical * vertical).squareRoot()
}

struct PathCurve {
    let points: [CGPoint]
    var start: CGPoint { return points[0] }
    var end: CGPoint { return points[points.count - 1] }

    func elevatedToCubic() -> PathCurve {
        guard points.count == 3 else { return self }
        let firstControl = pathMix(points[0], points[1], quadraticElevationRatio)
        let secondControl = pathMix(points[2], points[1], quadraticElevationRatio)
        return PathCurve(points: [points[0], firstControl, secondControl, points[2]])
    }

    func split(_ amount: CGFloat) -> (PathCurve, PathCurve) {
        var working = points
        var left = [start]
        var right = [end]
        while working.count > 1 {
            working = zip(working, working.dropFirst()).map { pathMix($0, $1, amount) }
            left.append(working[0])
            right.append(working[working.count - 1])
        }
        return (PathCurve(points: left), PathCurve(points: Array(right.reversed())))
    }

    func measureSegments(
        from startParameter: CGFloat = 0, to endParameter: CGFloat = 1, depth: Int = 0
    ) -> [CurveSegment] {
        let direct = pathDistance(start, end)
        if points.count == 2 {
            return [CurveSegment(start: startParameter, end: endParameter, length: direct)]
        }
        let broken = zip(points, points.dropFirst()).reduce(CGFloat.zero) { $0 + pathDistance($1.0, $1.1) }
        if depth >= trimMaximumDepth || broken - direct <= trimFlatnessTolerance {
            return [CurveSegment(start: startParameter, end: endParameter, length: (broken + direct) / 2)]
        }
        let middle = (startParameter + endParameter) / 2
        let (left, right) = split(0.5)
        return left.measureSegments(from: startParameter, to: middle, depth: depth + 1)
            + right.measureSegments(from: middle, to: endParameter, depth: depth + 1)
    }

    func parameter(at distance: CGFloat, in segments: [CurveSegment], length: CGFloat) -> CGFloat {
        if distance <= 0 { return 0 }
        if distance >= length { return 1 }
        if points.count == 2 { return distance / length }
        var covered: CGFloat = 0
        for segment in segments {
            if covered + segment.length >= distance, segment.length > 0 {
                let fraction = (distance - covered) / segment.length
                return segment.start + (segment.end - segment.start) * fraction
            }
            covered += segment.length
        }
        return 1
    }

    func add(to path: CGMutablePath) {
        switch points.count {
        case 2: path.addLine(to: end)
        case 3: path.addQuadCurve(to: end, control: points[1])
        default: path.addCurve(to: end, control1: points[1], control2: points[2])
        }
    }

    func flatten(_ tolerance: CGFloat, _ depth: Int = 0) -> [CGPoint] {
        let direct = pathDistance(start, end)
        let broken = zip(points, points.dropFirst()).reduce(CGFloat.zero) { $0 + pathDistance($1.0, $1.1) }
        if depth >= 10 || broken - direct <= tolerance { return [end] }
        let (left, right) = split(0.5)
        return left.flatten(tolerance, depth + 1) + right.flatten(tolerance, depth + 1)
    }
}

struct OutlinePart {
    let start: CGPoint
    var curves: [PathCurve] = []
    var closed = false
    var end: CGPoint { return curves.last?.end ?? start }
}

extension Path {
    var outlineParts: [OutlinePart] {
        var parts: [OutlinePart] = []
        var part: OutlinePart?
        forEach { element in
            switch element {
            case let .move(point):
                if let part { parts.append(part) }
                part = OutlinePart(start: point)
            case let .line(point):
                if let end = part?.end { part?.curves.append(PathCurve(points: [end, point])) }
            case let .quadCurve(point, control):
                if let end = part?.end { part?.curves.append(PathCurve(points: [end, control, point])) }
            case let .curve(point, first, second):
                if let end = part?.end { part?.curves.append(PathCurve(points: [end, first, second, point])) }
            case .closeSubpath:
                if var closed = part {
                    if closed.end != closed.start {
                        closed.curves.append(PathCurve(points: [closed.end, closed.start]))
                    }
                    closed.closed = true
                    parts.append(closed)
                    part = OutlinePart(start: closed.start)
                }
            }
        }
        if let part { parts.append(part) }
        return parts
    }
}

func trimmedOutline(_ path: Path, _ from: CGFloat, _ to: CGFloat) -> CGPath {
    let result = CGMutablePath()
    guard from.isFinite, to.isFinite, to > from, to > 0, from < 1 else { return result }
    if from <= 0 && to >= 1 { return path.cgPath }
    let parts = path.outlineParts.map { part in
        OutlinePart(
            start: part.start,
            curves: part.curves.map { $0.elevatedToCubic() },
            closed: part.closed)
    }
    let measured = parts.map { part in
        part.curves.map { curve -> ([CurveSegment], CGFloat) in
            let segments = curve.measureSegments()
            let totalLength = segments.reduce(CGFloat.zero) { $0 + $1.length }
            return (segments, totalLength)
        }
    }
    let total = measured.reduce(CGFloat.zero) { sum, part in
        sum + part.reduce(CGFloat.zero) { $0 + $1.1 }
    }
    guard total > 0 else { return result }
    let start = max(0, from) * total
    let end = min(1, to) * total
    var traversed: CGFloat = 0
    for (part, entries) in zip(parts, measured) {
        let firstDistance = traversed
        var hasStarted = false
        for (curve, entry) in zip(part.curves, entries) {
            let (segments, length) = entry
            defer { traversed += length }
            guard length > 0, traversed < end, traversed + length > start else { continue }
            let first = curve.parameter(at: start - traversed, in: segments, length: length)
            let last = curve.parameter(at: end - traversed, in: segments, length: length)
            guard last > first else { continue }
            let shortened = curve.split(last).0.split(first / last).1
            if !hasStarted {
                result.move(to: shortened.start)
                hasStarted = true
            }
            shortened.add(to: result)
        }
        if hasStarted, part.closed, start <= firstDistance, traversed <= end { result.closeSubpath() }
    }
    return result
}

// Finds where outlines overlap and which of their edges enclose the result.
//
// Used by filled and open path operations.
// Uses flattened curves to split edges at their crossings.
//
// Main parts, in order: edge math, boundary construction, and public operations.

import CoreGraphics

private func cross(_ first: CGPoint, _ second: CGPoint) -> CGFloat {
    return first.x * second.y - first.y * second.x
}

private func difference(_ first: CGPoint, _ second: CGPoint) -> CGPoint {
    return CGPoint(x: first.x - second.x, y: first.y - second.y)
}

private struct OutlineEdge {
    let start: CGPoint
    let end: CGPoint
    var vector: CGPoint { return difference(end, start) }

    func cuts(at other: OutlineEdge) -> [CGFloat] {
        let relative = difference(other.start, start)
        let divisor = cross(vector, other.vector)
        if divisor != 0 {
            let position = cross(relative, other.vector) / divisor
            let across = cross(relative, vector) / divisor
            return position > 0 && position < 1 && across >= 0 && across <= 1 ? [position] : []
        }
        guard cross(relative, vector) == 0 else { return [] }
        let useHorizontal = abs(vector.x) > abs(vector.y)
        return [other.start, other.end].map {
            useHorizontal ? ($0.x - start.x) / vector.x : ($0.y - start.y) / vector.y
        }.filter { $0 > 0 && $0 < 1 }
    }

    func pieces(cutBy edges: [OutlineEdge]) -> [OutlineEdge] {
        let cuts = Set(edges.flatMap { cuts(at: $0) } + [0, 1]).sorted()
        return zip(cuts, cuts.dropFirst()).map {
            OutlineEdge(start: pathMix(start, end, $0), end: pathMix(start, end, $1))
        }
    }
}

private extension OutlinePart {
    func edges(closing: Bool) -> [OutlineEdge] {
        var points = [start] + curves.flatMap { $0.flatten(0.0005) }
        if closing, let last = points.last, last != start { points.append(start) }
        return zip(points, points.dropFirst()).compactMap {
            $0 == $1 ? nil : OutlineEdge(start: $0, end: $1)
        }
    }
}

private struct OutlineRegion {
    let edges: [OutlineEdge]
    let evenOdd: Bool

    func includes(_ point: CGPoint) -> Bool {
        var winding = 0
        for edge in edges {
            if edge.start.y <= point.y && edge.end.y > point.y {
                if cross(edge.vector, difference(point, edge.start)) > 0 { winding += 1 }
            } else if edge.end.y <= point.y && edge.start.y > point.y {
                if cross(edge.vector, difference(point, edge.start)) < 0 { winding -= 1 }
            }
        }
        return evenOdd ? !winding.isMultiple(of: 2) : winding != 0
    }
}

private extension Path {
    func region(_ evenOdd: Bool) -> OutlineRegion {
        return OutlineRegion(edges: outlineParts.flatMap { $0.edges(closing: true) }, evenOdd: evenOdd)
    }

    func combining(
        _ other: Path, _ evenOdd: Bool, _ includes: (Bool, Bool) -> Bool
    ) -> Path {
        let first = region(evenOdd)
        let second = other.region(evenOdd)
        let edges = first.edges + second.edges
        let rectangle = boundingRect
        let span = max(rectangle.size.width, rectangle.size.height)
        let tolerance = max(0.00000001, span.isFinite ? span * 0.0000000001 : 0)
        func near(_ left: CGPoint, _ right: CGPoint) -> Bool { return pathDistance(left, right) <= tolerance }
        func enclosed(_ point: CGPoint) -> Bool { return includes(first.includes(point), second.includes(point)) }

        var boundary: [OutlineEdge] = []
        for edge in edges {
            for part in edge.pieces(cutBy: edges) where !near(part.start, part.end) {
                let center = pathMix(part.start, part.end, 0.5)
                let step = tolerance * 2 / pathDistance(part.start, part.end)
                let horizontal = -part.vector.y * step
                let vertical = part.vector.x * step
                let above = enclosed(CGPoint(x: center.x + horizontal, y: center.y + vertical))
                let below = enclosed(CGPoint(x: center.x - horizontal, y: center.y - vertical))
                guard above != below else { continue }
                let forward = above ? part : OutlineEdge(start: part.end, end: part.start)
                if !boundary.contains(where: { near($0.start, forward.start) && near($0.end, forward.end) }) {
                    boundary.append(forward)
                }
            }
        }
        let result = CGMutablePath()
        while let edge = boundary.popLast() {
            result.move(to: edge.start)
            result.addLine(to: edge.end)
            var point = edge.end
            while !near(point, edge.start), let index = boundary.firstIndex(where: { near($0.start, point) }) {
                point = boundary.remove(at: index).end
                result.addLine(to: point)
            }
            if near(point, edge.start) { result.closeSubpath() }
        }
        return Path(result)
    }

    func cuttingLine(_ other: Path, evenOdd: Bool, keepInside: Bool) -> Path {
        let region = other.region(evenOdd)
        let result = CGMutablePath()
        for part in outlineParts {
            var previous: CGPoint?
            for edge in part.edges(closing: false) {
                for piece in edge.pieces(cutBy: region.edges) {
                    guard region.includes(pathMix(piece.start, piece.end, 0.5)) == keepInside else {
                        previous = nil
                        continue
                    }
                    if previous != piece.start { result.move(to: piece.start) }
                    result.addLine(to: piece.end)
                    previous = piece.end
                }
            }
        }
        return Path(result)
    }
}

extension Path {
    public func normalized(eoFill: Bool = true) -> Path { return combining(Path(), eoFill) { first, _ in first } }
    public func union(_ other: Path, eoFill: Bool = false) -> Path {
        return combining(other, eoFill) { $0 || $1 }
    }
    public func intersection(_ other: Path, eoFill: Bool = false) -> Path {
        return combining(other, eoFill) { $0 && $1 }
    }
    public func subtracting(_ other: Path, eoFill: Bool = false) -> Path {
        return combining(other, eoFill) { $0 && !$1 }
    }
    public func symmetricDifference(_ other: Path, eoFill: Bool = false) -> Path {
        return combining(other, eoFill) { $0 != $1 }
    }
    public func lineIntersection(_ other: Path, eoFill: Bool = false) -> Path {
        return cuttingLine(other, evenOdd: eoFill, keepInside: true)
    }
    public func lineSubtraction(_ other: Path, eoFill: Bool = false) -> Path {
        return cuttingLine(other, evenOdd: eoFill, keepInside: false)
    }
}

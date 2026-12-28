// The outlines found in a picture.
//
// Used by programs that trace shapes, and by results that say the region they cover.
// Uses our Vision's `VNContour`.
//
// Main parts, in order: the observation, one contour and its measures, the region forms.

import CoreGraphics
import CoreMedia
import Foundation
import simd

@objc private protocol ContourPoints {
    @objc(normalizedPoints) func points() -> UnsafeRawPointer?
    @objc(pointCount) func count() -> Int
    @objc(gamebridgeImageShape) func shape() -> Double
}

public struct ContoursObservation: VisionObservation, @unchecked Sendable {
    let contours: [ContoursObservation.Contour]
    let origin: ObservationOrigin

    public var contourCount: Int {
        func count(_ each: [Contour]) -> Int {
            return each.reduce(0) { $0 + 1 + count($1.childContours) }
        }
        return count(contours)
    }

    public var normalizedPath: CGPath {
        let path = CGMutablePath()
        func add(_ contour: Contour) {
            path.addPath(contour.normalizedPath)
            contour.childContours.forEach(add)
        }
        contours.forEach(add)
        return path
    }

    public var topLevelContours: [ContoursObservation.Contour] { return contours }
    public var uuid: UUID { return origin.uuid }
    public var confidence: Float { return origin.confidence }
    public var timeRange: CMTimeRange? { return origin.timeRange }
    public var originatingRequestDescriptor: RequestDescriptor? { return origin.request }
    public var description: String { return "ContoursObservation \(contourCount) contours" }

    public func contourAtIndex(_ index: Int) -> ContoursObservation.Contour? {
        var left = index
        func find(_ each: [Contour]) -> Contour? {
            for contour in each {
                if left == 0 { return contour }
                left -= 1
                if let found = find(contour.childContours) { return found }
            }
            return nil
        }
        return index < 0 ? nil : find(contours)
    }

    public func countourAtIndexPath(_ indexPath: IndexPath) -> ContoursObservation.Contour? {
        var each = contours
        var found: Contour?
        for index in indexPath {
            guard each.indices.contains(index) else { return nil }
            found = each[index]
            each = each[index].childContours
        }
        return found
    }

    public static func == (a: ContoursObservation, b: ContoursObservation) -> Bool {
        return a.uuid == b.uuid
    }

    public var hashValue: Int { return uuid.hashValue }
}

extension ContoursObservation {
    public struct Contour: @unchecked Sendable, Equatable, Hashable, CustomStringConvertible {
        let spots: [SIMD2<Float>]
        let path: [Int]
        // Width over height of the picture the outline was traced on.
        let shape: Double
        public let childContours: [ContoursObservation.Contour]

        init(spots: [SIMD2<Float>], path: [Int] = [], children: [Contour] = [], shape: Double = 1) {
            (self.spots, self.path, childContours, self.shape) = (spots, path, children, shape)
        }

        init(outline: [NormalizedPoint]) {
            self.init(spots: outline.map { SIMD2<Float>(Float($0.x), Float($0.y)) })
        }

        // Apple answers the traced picture's width over height for every outline of it.
        public var aspectRatio: Float { return Float(shape) }

        public var indexPath: IndexPath { return IndexPath(indexes: path) }

        public var normalizedPath: CGPath {
            let drawn = CGMutablePath()
            drawn.addLines(between: points.map { $0.cgPoint })
            if !spots.isEmpty { drawn.closeSubpath() }
            return drawn
        }

        public var pointCount: Int { return spots.count }
        public var normalizedPoints: [simd_float2] { return spots }
        public var description: String { return "Contour of \(pointCount) points" }

        public func calculateArea(useOrientedArea: Bool = false) -> Double {
            var twice = 0.0
            for (index, spot) in spots.enumerated() {
                let next = spots[(index + 1) % spots.count]
                twice += Double(spot.x) * Double(next.y) - Double(next.x) * Double(spot.y)
            }
            // In units of the picture's width, squared.
            return (useOrientedArea ? twice / 2 : abs(twice) / 2) / shape
        }

        public func calculatePerimeter() -> Double {
            var length = 0.0
            for (index, spot) in spots.enumerated() {
                length += Double(simd_distance(spot, spots[(index + 1) % spots.count]))
            }
            return length
        }

        // A circle is round in the picture, so it is found with both axes in units of its width.
        public func boundingCircle() -> NormalizedCircle {
            let upright = points.map { NormalizedPoint(x: $0.x, y: $0.y / CGFloat(shape)) }
            let circle = NormalizedCircle.boundingCircle(for: upright)
            let center = NormalizedPoint(x: circle.center.x, y: circle.center.y * CGFloat(shape))
            // Apple's circle round an outline is this much wider than the smallest one.
            return NormalizedCircle(center: center, radius: circle.radius + 0.00001)
        }

        // Douglas and Peucker from the first point to the last: keeps the points further than
        // `epsilon`, in widths of the picture, from the line that is kept.
        public func polygonApproximation(epsilon: Float) throws -> ContoursObservation.Contour {
            guard epsilon >= 0 else { throw VisionError.invalidArgument("epsilon is less than zero") }
            guard spots.count > 2, epsilon > 0 else { return self }
            let upright = spots.map { SIMD2<Float>($0.x, $0.y / Float(shape)) }
            var kept = [Bool](repeating: false, count: spots.count)
            kept[0] = true
            kept[spots.count - 1] = true
            var spans = [(0, spots.count - 1)]
            while let span = spans.popLast() {
                let (first, last) = span
                var farthest = (first, epsilon)
                let line = upright[last] - upright[first]
                let length = simd_length(line)
                for index in (first + 1)..<max(last, first + 1) {
                    let out = upright[index] - upright[first]
                    let from = length > 0.000001 ? abs(line.x * out.y - line.y * out.x) / length : simd_length(out)
                    if from > farthest.1 { farthest = (index, from) }
                }
                if farthest.0 != first {
                    kept[farthest.0] = true
                    spans.append((first, farthest.0))
                    spans.append((farthest.0, last))
                }
            }
            let thinned = spots.indices.filter { kept[$0] }.map { spots[$0] }
            return Contour(spots: thinned, path: path, children: childContours, shape: shape)
        }

        public static func == (a: ContoursObservation.Contour, b: ContoursObservation.Contour) -> Bool {
            return a.spots == b.spots && a.path == b.path && a.childContours == b.childContours
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(spots)
            hasher.combine(path)
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }
    }
}

extension ContoursObservation.Contour {
    public var points: [NormalizedPoint] {
        return spots.map { NormalizedPoint(x: CGFloat($0.x), y: CGFloat($0.y)) }
    }

    public var boundingQuad: RectangleObservation {
        let box = boundingBox.cgRect
        return RectangleObservation(
            topLeft: NormalizedPoint(x: box.minX, y: box.maxY),
            topRight: NormalizedPoint(x: box.maxX, y: box.maxY),
            bottomRight: NormalizedPoint(x: box.maxX, y: box.minY),
            bottomLeft: NormalizedPoint(x: box.minX, y: box.minY))
    }

    public var boundingBox: NormalizedRect {
        let (xs, ys) = (spots.map { $0.x }, spots.map { $0.y })
        let (left, low) = (xs.min() ?? 0, ys.min() ?? 0)
        return NormalizedRect(
            x: CGFloat(left), y: CGFloat(low),
            width: CGFloat((xs.max() ?? 0) - left), height: CGFloat((ys.max() ?? 0) - low))
    }
}

private struct StoredContour: Codable {
    let spots: [SIMD2<Float>]
    let path: [Int]
    let children: [StoredContour]
    let shape: Double

    init(_ contour: ContoursObservation.Contour) {
        (spots, path, shape) = (contour.spots, contour.path, contour.shape)
        children = contour.childContours.map { StoredContour($0) }
    }

    var contour: ContoursObservation.Contour {
        return ContoursObservation.Contour(
            spots: spots, path: path, children: children.map { $0.contour }, shape: shape)
    }
}

extension ContoursObservation: Codable {
    private enum CodingKeys: String, CodingKey {
        case contours, origin
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(contours.map { StoredContour($0) }, forKey: .contours)
        try values.encode(origin, forKey: .origin)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        contours = try values.decode([StoredContour].self, forKey: .contours).map { $0.contour }
        origin = try values.decode(ObservationOrigin.self, forKey: .origin)
    }
}

extension ContoursObservation {
    public init(_ observation: VNContoursObservation) {
        self.init(observation, from: nil)
    }

    init(_ observation: VNContoursObservation, from descriptor: RequestDescriptor?) {
        func made(_ contour: VNContour) -> Contour {
            let raw = unsafeBitCast(contour, to: ContourPoints.self)
            var spots: [SIMD2<Float>] = []
            if let start = raw.points() {
                spots = Array(UnsafeBufferPointer(
                    start: start.assumingMemoryBound(to: SIMD2<Float>.self), count: max(raw.count(), 0)))
            }
            return Contour(
                spots: spots, path: Array(contour.indexPath),
                children: contour.childContours.map(made), shape: raw.shape())
        }
        contours = observation.topLevelContours.map(made)
        origin = ObservationOrigin(observation, from: descriptor)
    }
}

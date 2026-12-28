// Points, rectangles and circles in a picture's own measure: 0 to 1 from the lower left.
//
// Used by programs that place what Vision found over their picture.
// Uses nothing beyond Core Graphics.
//
// Main parts, in order: the point, the rectangle, the circle, the printed forms.

@_exported import Vision
import CoreGraphics
import Foundation

public enum CoordinateOrigin {
    case upperLeft
    case lowerLeft
}

extension CoordinateOrigin: Equatable {}
extension CoordinateOrigin: Hashable {}

public struct NormalizedPoint: Hashable, Equatable, Codable, Sendable, CustomStringConvertible {
    public let cgPoint: CGPoint

    public init(x: CGFloat, y: CGFloat) {
        cgPoint = CGPoint(x: x, y: y)
    }

    public init(normalizedPoint: CGPoint) {
        cgPoint = normalizedPoint
    }

    public init(imagePoint: CGPoint, in imageSize: CGSize) {
        self.init(imagePoint: imagePoint, in: imageSize, normalizedTo: .fullImage)
    }

    public init(imagePoint: CGPoint, in imageSize: CGSize, normalizedTo regionOfInterest: NormalizedRect) {
        let region = regionOfInterest.toImageCoordinates(imageSize)
        let x = region.width > 0 ? (imagePoint.x - region.origin.x) / region.width : 0
        let y = region.height > 0 ? (imagePoint.y - region.origin.y) / region.height : 0
        cgPoint = CGPoint(x: x, y: y)
    }

    public static var zero: NormalizedPoint { return NormalizedPoint(x: 0, y: 0) }

    public var x: CGFloat { return cgPoint.x }
    public var y: CGFloat { return cgPoint.y }

    public func toImageCoordinates(
        from regionOfInterest: NormalizedRect, imageSize: CGSize, origin: CoordinateOrigin = .lowerLeft
    ) -> CGPoint {
        let region = regionOfInterest.cgRect
        let full = CGPoint(x: region.origin.x + x * region.width, y: region.origin.y + y * region.height)
        return NormalizedPoint(normalizedPoint: full).toImageCoordinates(imageSize, origin: origin)
    }

    public func toImageCoordinates(_ imageSize: CGSize, origin: CoordinateOrigin = .lowerLeft) -> CGPoint {
        let up = origin == .lowerLeft ? y : 1 - y
        return CGPoint(x: x * imageSize.width, y: up * imageSize.height)
    }

    public func verticallyFlipped() -> NormalizedPoint {
        return NormalizedPoint(x: x, y: 1 - y)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
    }

    public var description: String { return "(\(x), \(y))" }

    public static func == (a: NormalizedPoint, b: NormalizedPoint) -> Bool {
        return a.cgPoint == b.cgPoint
    }
}

public struct NormalizedRect: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public let cgRect: CGRect

    public init(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) {
        cgRect = CGRect(x: x, y: y, width: width, height: height)
    }

    public init(imageRect: CGRect, in imageSize: CGSize) {
        self.init(imageRect: imageRect, in: imageSize, normalizedTo: .fullImage)
    }

    public init(imageRect: CGRect, in imageSize: CGSize, normalizedTo regionOfInterest: NormalizedRect) {
        let corner = NormalizedPoint(imagePoint: imageRect.origin, in: imageSize, normalizedTo: regionOfInterest)
        let region = regionOfInterest.toImageCoordinates(imageSize)
        let width = region.width > 0 ? imageRect.width / region.width : 0
        let height = region.height > 0 ? imageRect.height / region.height : 0
        cgRect = CGRect(x: corner.x, y: corner.y, width: width, height: height)
    }

    public init(normalizedRect: CGRect) {
        cgRect = normalizedRect
    }

    public static var fullImage: NormalizedRect { return NormalizedRect(x: 0, y: 0, width: 1, height: 1) }

    public var origin: CGPoint { return cgRect.origin }
    public var width: CGFloat { return cgRect.width }
    public var height: CGFloat { return cgRect.height }

    public func toImageCoordinates(_ imageSize: CGSize, origin: CoordinateOrigin = .lowerLeft) -> CGRect {
        let low = cgRect.origin.y
        let up = origin == .lowerLeft ? low : 1 - low - cgRect.height
        return CGRect(
            x: cgRect.origin.x * imageSize.width, y: up * imageSize.height,
            width: cgRect.width * imageSize.width, height: cgRect.height * imageSize.height)
    }

    public func toImageCoordinates(
        from regionOfInterest: NormalizedRect, imageSize: CGSize, origin: CoordinateOrigin = .lowerLeft
    ) -> CGRect {
        let region = regionOfInterest.cgRect
        let full = NormalizedRect(
            x: region.origin.x + cgRect.origin.x * region.width,
            y: region.origin.y + cgRect.origin.y * region.height,
            width: cgRect.width * region.width, height: cgRect.height * region.height)
        return full.toImageCoordinates(imageSize, origin: origin)
    }

    public func verticallyFlipped() -> NormalizedRect {
        return NormalizedRect(
            x: cgRect.origin.x, y: 1 - cgRect.origin.y - cgRect.height,
            width: cgRect.width, height: cgRect.height)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(cgRect.origin.x)
        hasher.combine(cgRect.origin.y)
        hasher.combine(cgRect.width)
        hasher.combine(cgRect.height)
    }

    public var description: String { return "\(cgRect)" }

    public static func == (a: NormalizedRect, b: NormalizedRect) -> Bool {
        return a.cgRect == b.cgRect
    }
}

public struct NormalizedCircle {
    public init(center: NormalizedPoint, radius: CGFloat) {
        (self.center, self.radius) = (center, radius)
    }

    public let center: NormalizedPoint
    public let radius: CGFloat

    public func contains(_ point: NormalizedPoint) -> Bool {
        return hypot(point.x - center.x, point.y - center.y) <= radius
    }

    public func contains(_ point: NormalizedPoint, inCircumferentialRingOfWidth ringWidth: CGFloat) -> Bool {
        let from = hypot(point.x - center.x, point.y - center.y)
        return abs(from - radius) <= ringWidth / 2
    }

    public static var zero: NormalizedCircle { return NormalizedCircle(center: .zero, radius: 0) }

    // The smallest circle round the points: Welzl's way, without shuffling.
    public static func boundingCircle(for points: [NormalizedPoint]) -> NormalizedCircle {
        let spots = points.map { $0.cgPoint }
        guard let first = spots.first else { return .zero }
        var circle = (first, CGFloat(0))
        func outside(_ point: CGPoint) -> Bool {
            return hypot(point.x - circle.0.x, point.y - circle.0.y) > circle.1 + 1e-9
        }
        func over(_ a: CGPoint, _ b: CGPoint) -> (CGPoint, CGFloat) {
            let middle = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
            return (middle, hypot(a.x - b.x, a.y - b.y) / 2)
        }
        func through(_ a: CGPoint, _ b: CGPoint, _ c: CGPoint) -> (CGPoint, CGFloat) {
            let (bx, by, cx, cy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y)
            let twice = 2 * (bx * cy - by * cx)
            if abs(twice) < 1e-12 {
                let pairs = [over(a, b), over(a, c), over(b, c)]
                return pairs.max { $0.1 < $1.1 } ?? over(a, b)
            }
            let x = (cy * (bx * bx + by * by) - by * (cx * cx + cy * cy)) / twice
            let y = (bx * (cx * cx + cy * cy) - cx * (bx * bx + by * by)) / twice
            return (CGPoint(x: a.x + x, y: a.y + y), hypot(x, y))
        }
        for (i, p) in spots.enumerated() where outside(p) {
            circle = (p, 0)
            for (j, q) in spots[..<i].enumerated() where outside(q) {
                circle = over(p, q)
                for third in spots[..<j] where outside(third) {
                    circle = through(p, q, third)
                }
            }
        }
        return NormalizedCircle(center: NormalizedPoint(normalizedPoint: circle.0), radius: circle.1)
    }
}

extension CGPoint {
    public var formattedDescription: String { return "(\(x), \(y))" }
}

extension CGSize {
    public var formattedDescription: String { return "(\(width), \(height))" }
}

extension CGRect {
    public var formattedDescription: String {
        return "\(origin.formattedDescription) \(size.formattedDescription)"
    }
}

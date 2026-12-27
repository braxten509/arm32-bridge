// Boxes with a corner and a size
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Rect3D {
    public func containsAny(of points: [Point3D]) -> Bool {
        contains(anyOf: points)
    }

    public func distance(to other: Rect3D) -> Double {
        simd_distance(origin.vector, other.origin.vector)
    }

    public func rotation(to other: Rect3D) -> Rotation3D {
        Vector3D(origin).rotation(to: Vector3D(other.origin))
    }

    public func translated(by size: Size3D) -> Rect3D {
        Rect3D(origin: Vector3D(origin.vector + size.vector), size: Vector3D(self.size.vector))
    }

    public var minX: Double {
        Swift.min(origin.x, origin.x + size.width)
    }

    public var minY: Double {
        Swift.min(origin.y, origin.y + size.height)
    }

    public var minZ: Double {
        Swift.min(origin.z, origin.z + size.depth)
    }

    public var midX: Double {
        origin.x + size.width / 2
    }

    public var midY: Double {
        origin.y + size.height / 2
    }

    public var midZ: Double {
        origin.z + size.depth / 2
    }

    public var maxX: Double {
        Swift.max(origin.x, origin.x + size.width)
    }

    public var maxY: Double {
        Swift.max(origin.y, origin.y + size.height)
    }

    public var maxZ: Double {
        Swift.max(origin.z, origin.z + size.depth)
    }

    public static func * (lhs: AffineTransform3D, rhs: Rect3D) -> Rect3D {
        Rect3D(points: rhs.cornerPoints.map { lhs * $0 })
    }

    public static func * (lhs: ProjectiveTransform3D, rhs: Rect3D) -> Rect3D {
        Rect3D(points: rhs.cornerPoints.map { lhs * $0 })
    }

    public static func * (lhs: Pose3D, rhs: Rect3D) -> Rect3D {
        rhs.applying(lhs)
    }

    public func unapplying(_ transform: AffineTransform3D) -> Rect3D {
        guard let back = transform.inverse else { return self }
        return back * self
    }

    public func unapplying(_ transform: ProjectiveTransform3D) -> Rect3D {
        guard let back = transform.inverse else { return self }
        return back * self
    }

    public func applying(_ pose: Pose3D) -> Rect3D {
        Rect3D(points: cornerPoints.map { $0.applying(pose) })
    }

    public func unapplying(_ pose: Pose3D) -> Rect3D {
        Rect3D(points: cornerPoints.map { $0.unapplying(pose) })
    }

    public func applying(_ scaledPose: ScaledPose3D) -> Rect3D {
        Rect3D(points: cornerPoints.map { $0.applying(scaledPose) })
    }

    public func unapplying(_ scaledPose: ScaledPose3D) -> Rect3D {
        Rect3D(points: cornerPoints.map { $0.unapplying(scaledPose) })
    }

    public func scaledBy(x: Double = 1, y: Double = 1, z: Double = 1) -> Rect3D {
        let factor = simd_double3(x, y, z)
        return Rect3D(origin: Vector3D(origin.vector * factor), size: Vector3D(size.vector * factor))
    }

    public func sheared(_ shear: AxisWithFactors) -> Rect3D {
        let matrix = spatialShear(shear)
        return Rect3D(points: cornerPoints.map { Point3D(matrix * $0.vector) })
    }

    public func contains(anyOf points: [Point3D]) -> Bool {
        points.contains { point in
            point.x >= minX && point.x <= maxX && point.y >= minY && point.y <= maxY
                && point.z >= minZ && point.z <= maxZ
        }
    }

    public mutating func formInset(by dXYZ: Size3D) {
        let corner = simd_double3(minX, minY, minZ) + dXYZ.vector
        let extent = simd_double3(maxX - minX, maxY - minY, maxZ - minZ) - dXYZ.vector * 2
        origin = Point3D(corner)
        size = Size3D(extent)
    }

    public func intersection(_ other: Rect3D) -> Rect3D? {
        let low = simd_max(simd_double3(minX, minY, minZ), simd_double3(other.minX, other.minY, other.minZ))
        let high = simd_min(simd_double3(maxX, maxY, maxZ), simd_double3(other.maxX, other.maxY, other.maxZ))
        if simd_reduce_min(high - low) < 0 { return nil }
        return Rect3D(origin: Vector3D(low), size: Vector3D(high - low))
    }

    public static func == (lhs: Rect3D, rhs: Rect3D) -> Bool {
        return lhs.origin == rhs.origin && lhs.size == rhs.size
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Rect3DCodingKeys.self)
        try values.encode(origin, forKey: .origin)
        try values.encode(size, forKey: .size)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Rect3DCodingKeys.self)
        let origin = try values.decode(Point3D.self, forKey: .origin)
        let size = try values.decode(Size3D.self, forKey: .size)
        self.init()
                self.origin = origin
                self.size = size
    }

    public init(origin: simd_double3 = .zero, size: simd_double3) {
        self.init()
        self.origin = Point3D(origin)
        self.size = Size3D(size)
    }

    public init(origin: Vector3D = .zero, size: Vector3D) {
        self.init(origin: origin.vector, size: size.vector)
    }

    public init(center: simd_double3 = .zero, size: simd_double3) {
        self.init(origin: center - size / 2, size: size)
    }

    public init(center: Vector3D = .zero, size: Vector3D) {
        self.init(origin: center.vector - size.vector / 2, size: size.vector)
    }

    public init(points: [Point3D]) {
        let box = spatialBounds(points.map { $0.vector })
        self.init(origin: box.low, size: box.high - box.low)
    }

    public var cornerPoints: [Point3D] {
        (0 ..< 8).map { corner in
            Point3D(
                x: corner & 1 == 0 ? minX : maxX, y: corner & 2 == 0 ? minY : maxY, z: corner & 4 == 0 ? minZ : maxZ)
        }
    }

    public var description: String {
        "(origin: \(origin), size: \(size))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["origin": origin, "size": size],
            displayStyle: .struct)
    }

    public init(origin: simd_float3 = .zero, size: simd_float3) {
        self.init(
            origin: simd_double3(Double(origin.x), Double(origin.y), Double(origin.z)),
            size: simd_double3(Double(size.x), Double(size.y), Double(size.z)))
    }

    public init(center: simd_float3 = .zero, size: simd_float3) {
        self.init(
            center: Vector3D(Vector3DFloat(x: center.x, y: center.y, z: center.z)),
            size: Vector3D(Vector3DFloat(x: size.x, y: size.y, z: size.z)))
    }

    public init(_ rect: Rect3DFloat) {
        self.init()
        origin = Point3D(rect.origin)
        size = Size3D(rect.size)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(origin)
        hasher.combine(size)
    }
}

private enum Rect3DCodingKeys: String, CodingKey {
    case origin, size
}

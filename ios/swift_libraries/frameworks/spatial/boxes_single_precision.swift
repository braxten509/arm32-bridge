// Boxes with a corner and a size, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Rect3DFloat {
    public var minX: Float {
        Swift.min(origin.x, origin.x + size.width)
    }

    public var minY: Float {
        Swift.min(origin.y, origin.y + size.height)
    }

    public var minZ: Float {
        Swift.min(origin.z, origin.z + size.depth)
    }

    public var midX: Float {
        origin.x + size.width / 2
    }

    public var midY: Float {
        origin.y + size.height / 2
    }

    public var midZ: Float {
        origin.z + size.depth / 2
    }

    public var maxX: Float {
        Swift.max(origin.x, origin.x + size.width)
    }

    public var maxY: Float {
        Swift.max(origin.y, origin.y + size.height)
    }

    public var maxZ: Float {
        Swift.max(origin.z, origin.z + size.depth)
    }

    public func unapplying(_ transform: AffineTransform3DFloat) -> Rect3DFloat {
        guard let back = transform.inverse else { return self }
        return back * self
    }

    public func unapplying(_ transform: ProjectiveTransform3DFloat) -> Rect3DFloat {
        guard let back = transform.inverse else { return self }
        return back * self
    }

    public func applying(_ pose: Pose3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: cornerPoints.map { $0.applying(pose) })
    }

    public func unapplying(_ pose: Pose3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: cornerPoints.map { $0.unapplying(pose) })
    }

    public func applying(_ scaledPose: ScaledPose3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: cornerPoints.map { $0.applying(scaledPose) })
    }

    public func unapplying(_ scaledPose: ScaledPose3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: cornerPoints.map { $0.unapplying(scaledPose) })
    }

    public func scaledBy(x: Float = 1, y: Float = 1, z: Float = 1) -> Rect3DFloat {
        let factor = simd_float3(x, y, z)
        return Rect3DFloat(origin: Vector3DFloat(origin.vector * factor), size: Vector3DFloat(size.vector * factor))
    }

    public func sheared(_ shear: AxisWithFactors) -> Rect3DFloat {
        let matrix = spatialShear(spatialNarrowed(shear))
        return Rect3DFloat(points: cornerPoints.map { Point3DFloat(matrix * $0.vector) })
    }

    public func contains(anyOf points: [Point3DFloat]) -> Bool {
        points.contains { point in
            point.x >= minX && point.x <= maxX && point.y >= minY && point.y <= maxY
                && point.z >= minZ && point.z <= maxZ
        }
    }

    public mutating func formInset(by dXYZ: Size3DFloat) {
        let corner = simd_float3(minX, minY, minZ) + dXYZ.vector
        let extent = simd_float3(maxX - minX, maxY - minY, maxZ - minZ) - dXYZ.vector * 2
        origin = Point3DFloat(corner)
        size = Size3DFloat(extent)
    }

    public func intersection(_ other: Rect3DFloat) -> Rect3DFloat? {
        let low = simd_max(simd_float3(minX, minY, minZ), simd_float3(other.minX, other.minY, other.minZ))
        let high = simd_min(simd_float3(maxX, maxY, maxZ), simd_float3(other.maxX, other.maxY, other.maxZ))
        if simd_reduce_min(high - low) < 0 { return nil }
        return Rect3DFloat(origin: Vector3DFloat(low), size: Vector3DFloat(high - low))
    }

    public static func == (lhs: Rect3DFloat, rhs: Rect3DFloat) -> Bool {
        return lhs.origin == rhs.origin && lhs.size == rhs.size
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Rect3DFloatCodingKeys.self)
        try values.encode(origin, forKey: .origin)
        try values.encode(size, forKey: .size)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Rect3DFloatCodingKeys.self)
        let origin = try values.decode(Point3DFloat.self, forKey: .origin)
        let size = try values.decode(Size3DFloat.self, forKey: .size)
        self.init()
                self.origin = origin
                self.size = size
    }

    public init(origin: simd_float3 = .zero, size: simd_float3) {
        self.init()
        self.origin = Point3DFloat(origin)
        self.size = Size3DFloat(size)
    }

    public init(origin: Vector3DFloat = .zero, size: Vector3DFloat) {
        self.init(origin: origin.vector, size: size.vector)
    }

    public init(center: simd_float3 = .zero, size: simd_float3) {
        self.init(origin: center - size / 2, size: size)
    }

    public init(center: Vector3DFloat = .zero, size: Vector3DFloat) {
        self.init(origin: center.vector - size.vector / 2, size: size.vector)
    }

    public init(points: [Point3DFloat]) {
        let box = spatialBounds(points.map { $0.vector })
        self.init(origin: box.low, size: box.high - box.low)
    }

    public var cornerPoints: [Point3DFloat] {
        (0 ..< 8).map { corner in
            Point3DFloat(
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

    public init(origin: simd_double3 = .zero, size: simd_double3) {
        self.init(
            origin: simd_float3(Float(origin.x), Float(origin.y), Float(origin.z)),
            size: simd_float3(Float(size.x), Float(size.y), Float(size.z)))
    }

    public init(center: simd_double3 = .zero, size: simd_double3) {
        self.init(
            center: simd_float3(Float(center.x), Float(center.y), Float(center.z)),
            size: simd_float3(Float(size.x), Float(size.y), Float(size.z)))
    }

    public static func * (lhs: AffineTransform3DFloat, rhs: Rect3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: rhs.cornerPoints.map { lhs * $0 })
    }

    public static func * (lhs: ProjectiveTransform3DFloat, rhs: Rect3DFloat) -> Rect3DFloat {
        Rect3DFloat(points: rhs.cornerPoints.map { lhs * $0 })
    }

    public static func * (lhs: Pose3DFloat, rhs: Rect3DFloat) -> Rect3DFloat {
        rhs.applying(lhs)
    }

    public init(_ rect: Rect3D) {
        self.init()
        origin = Point3DFloat(rect.origin)
        size = Size3DFloat(rect.size)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(origin)
        hasher.combine(size)
    }
}

private enum Rect3DFloatCodingKeys: String, CodingKey {
    case origin, size
}

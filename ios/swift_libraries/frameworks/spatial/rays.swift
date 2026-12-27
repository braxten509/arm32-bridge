// Rays with a start and a direction
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Ray3D {
    public func translated(by size: Size3D) -> Ray3D {
        Ray3D(origin: Point3D(origin.vector + size.vector), direction: direction)
    }

    public static func * (lhs: Pose3D, rhs: Ray3D) -> Ray3D {
        rhs.applying(lhs)
    }

    public init(origin: Point3D = .zero, direction: Vector3D) {
        self.init()
        let length = simd_length(direction.vector)
        self.origin = origin
        self.direction = length == 0 ? direction : Vector3D(direction.vector / length)
    }

    public init(origin: simd_double3 = .zero, direction: simd_double3) {
        self.init(origin: Point3D(origin), direction: Vector3D(direction))
    }

    public init(origin: simd_float3 = .zero, direction: simd_float3) {
        self.init(
            origin: Point3D(Point3DFloat(x: origin.x, y: origin.y, z: origin.z)),
            direction: Vector3D(Vector3DFloat(x: direction.x, y: direction.y, z: direction.z)))
    }

    public func intersects(_ rect: Rect3D) -> Bool {
        // The stretch of the ray inside each pair of walls must overlap.
        var near = 0.0
        var far = Double.infinity
        let start = origin.vector
        let way = direction.vector
        let low = simd_double3(rect.minX, rect.minY, rect.minZ)
        let high = simd_double3(rect.maxX, rect.maxY, rect.maxZ)
        for axis in 0 ..< 3 {
            if way[axis] == 0 {
                if start[axis] < low[axis] || start[axis] > high[axis] { return false }
                continue
            }
            let first = (low[axis] - start[axis]) / way[axis]
            let second = (high[axis] - start[axis]) / way[axis]
            near = Swift.max(near, Swift.min(first, second))
            far = Swift.min(far, Swift.max(first, second))
        }
        return near <= far
    }

    public func applying(_ pose: Pose3D) -> Ray3D {
        Ray3D(origin: origin.applying(pose), direction: direction.applying(pose))
    }

    public mutating func apply(_ pose: Pose3D) {
        self = applying(pose)
    }

    public func unapplying(_ scaledPose: ScaledPose3D) -> Ray3D {
        Ray3D(origin: origin.unapplying(scaledPose), direction: direction.unapplying(scaledPose))
    }

    public func applying(_ scaledPose: ScaledPose3D) -> Ray3D {
        Ray3D(origin: origin.applying(scaledPose), direction: direction.applying(scaledPose))
    }

    public func applying(_ transform: AffineTransform3D) -> Ray3D {
        Ray3D(origin: transform * origin, direction: direction.applying(transform))
    }

    public func unapplying(_ transform: AffineTransform3D) -> Ray3D {
        guard let back = transform.inverse else { return self }
        return applying(back)
    }

    public func applying(_ transform: ProjectiveTransform3D) -> Ray3D {
        let end = transform * Point3D(origin.vector + direction.vector)
        let start = transform * origin
        return Ray3D(origin: start, direction: Vector3D(end.vector - start.vector))
    }

    public func unapplying(_ transform: ProjectiveTransform3D) -> Ray3D {
        guard let back = transform.inverse else { return self }
        return applying(back)
    }

    public func unapplying(_ pose: Pose3D) -> Ray3D {
        Ray3D(origin: origin.unapplying(pose), direction: direction.unapplying(pose))
    }

    public func rotated(by rotation: Rotation3D, around pivot: Point3D) -> Ray3D {
        rotated(by: rotation.quaternion, around: pivot)
    }

    public func rotated(by quaternion: simd_quatd, around pivot: Point3D) -> Ray3D {
        let start = simd_act(quaternion, origin.vector - pivot.vector) + pivot.vector
        return Ray3D(origin: Point3D(start), direction: Vector3D(simd_act(quaternion, direction.vector)))
    }

    public var isNaN: Bool {
        origin.x.isNaN || origin.y.isNaN || origin.z.isNaN
            || direction.x.isNaN || direction.y.isNaN || direction.z.isNaN
    }

    public var isFinite: Bool {
        origin.x.isFinite && origin.y.isFinite && origin.z.isFinite
            && direction.x.isFinite && direction.y.isFinite && direction.z.isFinite
    }

    public var isZero: Bool {
        origin.vector == simd_double3() && direction.vector == simd_double3()
    }

    public func rotated(by rotation: Rotation3D) -> Ray3D {
        rotated(by: rotation.quaternion, around: Point3D(simd_double3()))
    }

    public func rotated(by quaternion: simd_quatd) -> Ray3D {
        rotated(by: quaternion, around: Point3D(simd_double3()))
    }

    public static func == (lhs: Ray3D, rhs: Ray3D) -> Bool {
        return lhs.origin == rhs.origin && lhs.direction == rhs.direction
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Ray3DCodingKeys.self)
        try values.encode(origin, forKey: .origin)
        try values.encode(direction, forKey: .direction)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Ray3DCodingKeys.self)
        let origin = try values.decode(Point3D.self, forKey: .origin)
        let direction = try values.decode(Vector3D.self, forKey: .direction)
        self.init()
                self.origin = origin
                self.direction = direction
    }

    public var description: String {
        "(origin: \(origin), direction: \(direction))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["origin": origin, "direction": direction],
            displayStyle: .struct)
    }

    public init(_ ray: Ray3DFloat) {
        self.init()
        origin = Point3D(ray.origin)
        direction = Vector3D(ray.direction)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(origin)
        hasher.combine(direction)
    }
}

private enum Ray3DCodingKeys: String, CodingKey {
    case origin, direction
}

// Rays with a start and a direction, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Ray3DFloat {
    public static func * (lhs: Pose3DFloat, rhs: Ray3DFloat) -> Ray3DFloat {
        rhs.applying(lhs)
    }

    public init(_ ray: Ray3D) {
        self.init()
        origin = Point3DFloat(ray.origin)
        direction = Vector3DFloat(ray.direction)
    }

    public init(origin: Point3DFloat = .zero, direction: Vector3DFloat) {
        self.init()
        let length = simd_length(direction.vector)
        self.origin = origin
        self.direction = length == 0 ? direction : Vector3DFloat(direction.vector / length)
    }

    public init(origin: simd_float3 = .zero, direction: simd_float3) {
        self.init(origin: Point3DFloat(origin), direction: Vector3DFloat(direction))
    }

    public func intersects(_ rect: Rect3DFloat) -> Bool {
        // The stretch of the ray inside each pair of walls must overlap.
        var near: Float = 0.0
        var far = Float.infinity
        let start = origin.vector
        let way = direction.vector
        let low = simd_float3(rect.minX, rect.minY, rect.minZ)
        let high = simd_float3(rect.maxX, rect.maxY, rect.maxZ)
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

    public func applying(_ pose: Pose3DFloat) -> Ray3DFloat {
        Ray3DFloat(origin: origin.applying(pose), direction: direction.applying(pose))
    }

    public mutating func apply(_ pose: Pose3DFloat) {
        self = applying(pose)
    }

    public func unapplying(_ scaledPose: ScaledPose3DFloat) -> Ray3DFloat {
        Ray3DFloat(origin: origin.unapplying(scaledPose), direction: direction.unapplying(scaledPose))
    }

    public func applying(_ scaledPose: ScaledPose3DFloat) -> Ray3DFloat {
        Ray3DFloat(origin: origin.applying(scaledPose), direction: direction.applying(scaledPose))
    }

    public func applying(_ transform: AffineTransform3DFloat) -> Ray3DFloat {
        Ray3DFloat(origin: transform * origin, direction: direction.applying(transform))
    }

    public func unapplying(_ transform: AffineTransform3DFloat) -> Ray3DFloat {
        guard let back = transform.inverse else { return self }
        return applying(back)
    }

    public func applying(_ transform: ProjectiveTransform3DFloat) -> Ray3DFloat {
        let end = transform * Point3DFloat(origin.vector + direction.vector)
        let start = transform * origin
        return Ray3DFloat(origin: start, direction: Vector3DFloat(end.vector - start.vector))
    }

    public func unapplying(_ transform: ProjectiveTransform3DFloat) -> Ray3DFloat {
        guard let back = transform.inverse else { return self }
        return applying(back)
    }

    public func unapplying(_ pose: Pose3DFloat) -> Ray3DFloat {
        Ray3DFloat(origin: origin.unapplying(pose), direction: direction.unapplying(pose))
    }

    public func rotated(by rotation: Rotation3DFloat, around pivot: Point3DFloat) -> Ray3DFloat {
        rotated(by: rotation.quaternion, around: pivot)
    }

    public func rotated(by quaternion: simd_quatf, around pivot: Point3DFloat) -> Ray3DFloat {
        let start = simd_act(quaternion, origin.vector - pivot.vector) + pivot.vector
        return Ray3DFloat(origin: Point3DFloat(start), direction: Vector3DFloat(simd_act(quaternion, direction.vector)))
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
        origin.vector == simd_float3() && direction.vector == simd_float3()
    }

    public func rotated(by rotation: Rotation3DFloat) -> Ray3DFloat {
        rotated(by: rotation.quaternion, around: Point3DFloat(simd_float3()))
    }

    public func rotated(by quaternion: simd_quatf) -> Ray3DFloat {
        rotated(by: quaternion, around: Point3DFloat(simd_float3()))
    }

    public static func == (lhs: Ray3DFloat, rhs: Ray3DFloat) -> Bool {
        return lhs.origin == rhs.origin && lhs.direction == rhs.direction
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Ray3DFloatCodingKeys.self)
        try values.encode(origin, forKey: .origin)
        try values.encode(direction, forKey: .direction)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Ray3DFloatCodingKeys.self)
        let origin = try values.decode(Point3DFloat.self, forKey: .origin)
        let direction = try values.decode(Vector3DFloat.self, forKey: .direction)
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

    public func hash(into hasher: inout Hasher) {
        hasher.combine(origin)
        hasher.combine(direction)
    }
}

private enum Ray3DFloatCodingKeys: String, CodingKey {
    case origin, direction
}

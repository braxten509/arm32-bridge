// Points in three dimensions, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Point3DFloat {
    public init(_ coords: SphericalCoordinates3DFloat) {
        self.init(spatialCartesian(coords.radius, coords.inclination.radians, coords.azimuth.radians))
    }

    public init(_ source: simd_packed_float4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public init(_ xyz: simd_double3) {
        self.init(x: Float(xyz.x), y: Float(xyz.y), z: Float(xyz.z))
    }

    public init<T: BinaryFloatingPoint>(x: T, y: T, z: T) {
        self.init(x: Float(x), y: Float(y), z: Float(z))
    }

    public static func + (lhs: Point3DFloat, rhs: Size3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func += (lhs: inout Point3DFloat, rhs: Size3DFloat) {
        lhs = Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func + (lhs: Size3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Point3DFloat, rhs: Size3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector - rhs.vector)
    }

    public static func -= (lhs: inout Point3DFloat, rhs: Size3DFloat) {
        lhs = Point3DFloat(lhs.vector - rhs.vector)
    }

    public static func - (lhs: Size3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector - rhs.vector)
    }

    public static prefix func - (value: Point3DFloat) -> Point3DFloat {
        Point3DFloat(-value.vector)
    }

    public static func * (lhs: Float, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs * rhs.vector)
    }

    public static func *= (lhs: inout Point3DFloat, rhs: Float) {
        lhs = Point3DFloat(lhs.vector * rhs)
    }

    public static func * (lhs: Point3DFloat, rhs: Float) -> Point3DFloat {
        Point3DFloat(lhs.vector * rhs)
    }

    public static func / (lhs: Point3DFloat, rhs: Float) -> Point3DFloat {
        Point3DFloat(lhs.vector / rhs)
    }

    public static func /= (lhs: inout Point3DFloat, rhs: Float) {
        lhs = Point3DFloat(lhs.vector / rhs)
    }

    public static func * (lhs: AffineTransform3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.matrix * simd_float4(rhs.vector.x, rhs.vector.y, rhs.vector.z, 1))
    }

    public static func * (lhs: ProjectiveTransform3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(spatialProjected(lhs.matrix, rhs.vector))
    }

    public static func * (lhs: Pose3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        rhs.applying(lhs)
    }

    public static func - (lhs: Point3DFloat, rhs: Point3DFloat) -> Vector3DFloat {
        Vector3DFloat(lhs.vector - rhs.vector)
    }

    public static func += (lhs: inout Point3DFloat, rhs: Vector3DFloat) {
        lhs = Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func -= (lhs: inout Point3DFloat, rhs: Vector3DFloat) {
        lhs = Point3DFloat(lhs.vector - rhs.vector)
    }

    public init(_ point: Point3D) {
        self.init(x: Float(point.x), y: Float(point.y), z: Float(point.z))
    }

    public init(x: Float = 0, y: Float = 0, z: Float = 0) {
        self.init(simd_float3(x, y, z))
    }

    public init(_ xyz: simd_float3) {
        self.init()
        vector = xyz
    }

    public init(_ xyz: Vector3DFloat) {
        self.init(x: xyz.x, y: xyz.y, z: xyz.z)
    }

    public init(_ size: Size3DFloat) {
        self.init(x: size.width, y: size.height, z: size.depth)
    }

    public func applying(_ pose: Pose3DFloat) -> Point3DFloat {
        Point3DFloat(simd_act(pose.rotation.quaternion, vector) + pose.position.vector)
    }

    public func unapplying(_ pose: Pose3DFloat) -> Point3DFloat {
        Point3DFloat(simd_act(pose.rotation.quaternion.inverse, vector - pose.position.vector))
    }

    public func applying(_ scaledPose: ScaledPose3DFloat) -> Point3DFloat {
        Point3DFloat(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale) + scaledPose.position.vector)
    }

    public func unapplying(_ pose: ScaledPose3DFloat) -> Point3DFloat {
        Point3DFloat(simd_act(pose.rotation.quaternion.inverse, vector - pose.position.vector) / pose.scale)
    }

    public func isApproximatelyEqual(to other: Point3DFloat, tolerance: Float = sqrt(.ulpOfOne)) -> Bool {
        simd_reduce_max(simd_abs(vector - other.vector)) <= tolerance
    }

    public func distance(to other: Point3DFloat) -> Float {
        simd_distance(vector, other.vector)
    }

    public static func == (lhs: Point3DFloat, rhs: Point3DFloat) -> Bool {
        lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Point3DFloatCodingKeys.self)
        try values.encode(x, forKey: .x)
        try values.encode(y, forKey: .y)
        try values.encode(z, forKey: .z)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Point3DFloatCodingKeys.self)
        self.init(
            x: try values.decode(Float.self, forKey: .x),
            y: try values.decode(Float.self, forKey: .y),
            z: try values.decode(Float.self, forKey: .z))
    }

    public var description: String {
        "(x: \(x), y: \(y), z: \(z))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["x": x, "y": y, "z": z], displayStyle: .struct)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

private enum Point3DFloatCodingKeys: String, CodingKey {
    case x, y, z
}

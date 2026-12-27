// Vectors in three dimensions, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Vector3DFloat {
    public static let right = Vector3DFloat(x: 1)

    public static let up = Vector3DFloat(y: 1)

    public static let forward = Vector3DFloat(z: 1)

    public init(x: Float = 0, y: Float = 0, z: Float = 0) {
        self.init(simd_float3(x, y, z))
    }

    public init(_ xyz: simd_float3) {
        self.init()
        vector = xyz
    }

    public init(_ size: Size3DFloat) {
        self.init(x: size.width, y: size.height, z: size.depth)
    }

    public init(_ point: Point3DFloat) {
        self.init(x: point.x, y: point.y, z: point.z)
    }

    public init(_ axis: RotationAxis3DFloat) {
        self.init(x: axis.x, y: axis.y, z: axis.z)
    }

    public func dot(_ other: Vector3DFloat) -> Float {
        simd_dot(vector, other.vector)
    }

    public func cross(_ other: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_cross(vector, other.vector))
    }

    public var normalized: Vector3DFloat {
        length == 0 ? self : Vector3DFloat(vector / length)
    }

    public mutating func normalize() {
        self = normalized
    }

    public func projected(_ other: Vector3DFloat) -> Vector3DFloat {
        let size = other.lengthSquared
        return size == 0 ? Vector3DFloat() : Vector3DFloat(other.vector * (dot(other) / size))
    }

    public func reflected(_ normal: Vector3DFloat) -> Vector3DFloat {
        let unit = normal.normalized
        return Vector3DFloat(vector - unit.vector * (2 * dot(unit)))
    }

    public var length: Float {
        simd_length(vector)
    }

    public var lengthSquared: Float {
        simd_length_squared(vector)
    }

    public func applying(_ transform: AffineTransform3DFloat) -> Vector3DFloat {
        Vector3DFloat(transform.matrix * simd_float4(vector.x, vector.y, vector.z, 0))
    }

    public func applying(_ transform: ProjectiveTransform3DFloat) -> Vector3DFloat {
        Vector3DFloat(spatialDirection(transform.matrix, vector))
    }

    public func unapplying(_ transform: AffineTransform3DFloat) -> Vector3DFloat {
        guard let back = transform.inverse else { return Vector3DFloat(simd_float3(repeating: .nan)) }
        return applying(back)
    }

    public func unapplying(_ transform: ProjectiveTransform3DFloat) -> Vector3DFloat {
        guard let back = transform.inverse else { return Vector3DFloat(simd_float3(repeating: .nan)) }
        return applying(back)
    }

    public func applying(_ pose: Pose3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_act(pose.rotation.quaternion, vector))
    }

    public func unapplying(_ pose: Pose3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_act(pose.rotation.quaternion.inverse, vector))
    }

    public func applying(_ scaledPose: ScaledPose3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale))
    }

    public func unapplying(_ scaledPose: ScaledPose3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_act(scaledPose.rotation.quaternion.inverse, vector) / scaledPose.scale)
    }

    public func rotated(by rotation: Rotation3DFloat) -> Vector3DFloat {
        Vector3DFloat(simd_act(rotation.quaternion, vector))
    }

    public func rotated(by quaternion: simd_quatf) -> Vector3DFloat {
        Vector3DFloat(simd_act(quaternion, vector))
    }

    public func rotation(to other: Vector3DFloat) -> Rotation3DFloat {
        let from = simd_length(vector)
        let to = simd_length(other.vector)
        if from == 0 || to == 0 { return Rotation3DFloat() }
        return Rotation3DFloat(quaternion: simd_quatf(from: vector / from, to: other.vector / to))
    }

    public func scaledBy(x: Float = 1, y: Float = 1, z: Float = 1) -> Vector3DFloat {
        Vector3DFloat(vector * simd_float3(x, y, z))
    }

    public func scaled(by size: Size3DFloat) -> Vector3DFloat {
        Vector3DFloat(vector * size.vector)
    }

    public func uniformlyScaled(by scale: Float) -> Vector3DFloat {
        Vector3DFloat(vector * scale)
    }

    public func sheared(_ shear: AxisWithFactors) -> Vector3DFloat {
        Vector3DFloat(spatialShear(spatialNarrowed(shear)) * vector)
    }

    public static func == (lhs: Vector3DFloat, rhs: Vector3DFloat) -> Bool {
        lhs.x == rhs.x && lhs.y == rhs.y && lhs.z == rhs.z
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Vector3DFloatCodingKeys.self)
        try values.encode(x, forKey: .x)
        try values.encode(y, forKey: .y)
        try values.encode(z, forKey: .z)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Vector3DFloatCodingKeys.self)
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

    public static func lerp(from: Vector3DFloat, to: Vector3DFloat, t: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(from.vector + (to.vector - from.vector) * t.vector)
    }

    public static func smoothstep(edge0: Vector3DFloat, edge1: Vector3DFloat, x: Vector3DFloat) -> Vector3DFloat {
        let raw = (x.vector - edge0.vector) / (edge1.vector - edge0.vector)
        let part = simd_clamp(raw, simd_float3(repeating: 0), simd_float3(repeating: 1))
        return Vector3DFloat(part * part * (simd_float3(repeating: 3) - 2 * part))
    }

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

    public static func + (lhs: Point3DFloat, rhs: Vector3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func + (lhs: Vector3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Point3DFloat, rhs: Vector3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector - rhs.vector)
    }

    public static func - (lhs: Vector3DFloat, rhs: Point3DFloat) -> Point3DFloat {
        Point3DFloat(lhs.vector - rhs.vector)
    }

    public static prefix func - (vector: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(-vector.vector)
    }

    public static func + (lhs: Vector3DFloat, rhs: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(lhs.vector + rhs.vector)
    }

    public static func += (lhs: inout Vector3DFloat, rhs: Vector3DFloat) {
        lhs = Vector3DFloat(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Vector3DFloat, rhs: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(lhs.vector - rhs.vector)
    }

    public static func -= (lhs: inout Vector3DFloat, rhs: Vector3DFloat) {
        lhs = Vector3DFloat(lhs.vector - rhs.vector)
    }

    public static func * (lhs: Float, rhs: Vector3DFloat) -> Vector3DFloat {
        Vector3DFloat(lhs * rhs.vector)
    }

    public static func * (lhs: Vector3DFloat, rhs: Float) -> Vector3DFloat {
        Vector3DFloat(lhs.vector * rhs)
    }

    public static func *= (lhs: inout Vector3DFloat, rhs: Float) {
        lhs = Vector3DFloat(lhs.vector * rhs)
    }

    public static func / (lhs: Vector3DFloat, rhs: Float) -> Vector3DFloat {
        Vector3DFloat(lhs.vector / rhs)
    }

    public static func /= (lhs: inout Vector3DFloat, rhs: Float) {
        lhs = Vector3DFloat(lhs.vector / rhs)
    }

    public static func * (lhs: AffineTransform3DFloat, rhs: Vector3DFloat) -> Vector3DFloat {
        rhs.applying(lhs)
    }

    public static func * (lhs: ProjectiveTransform3DFloat, rhs: Vector3DFloat) -> Vector3DFloat {
        rhs.applying(lhs)
    }

    public static func * (lhs: Pose3DFloat, rhs: Vector3DFloat) -> Vector3DFloat {
        rhs.applying(lhs)
    }

    public static func + (lhs: Size3DFloat, rhs: Vector3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector + rhs.vector)
    }

    public static func + (lhs: Vector3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Size3DFloat, rhs: Vector3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector - rhs.vector)
    }

    public static func - (lhs: Vector3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector - rhs.vector)
    }

    public init(_ vector: Vector3D) {
        self.init(x: Float(vector.x), y: Float(vector.y), z: Float(vector.z))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
        hasher.combine(z)
    }
}

private enum Vector3DFloatCodingKeys: String, CodingKey {
    case x, y, z
}

// Sizes in three dimensions, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Size3DFloat {
    public init(_ source: simd_packed_float4) {
        self.init(width: source.x, height: source.y, depth: source.z)
    }

    public init(_ xyz: simd_double3) {
        self.init(width: Float(xyz.x), height: Float(xyz.y), depth: Float(xyz.z))
    }

    public init<T: BinaryFloatingPoint>(width: T, height: T, depth: T) {
        self.init(width: Float(width), height: Float(height), depth: Float(depth))
    }

    public static prefix func - (size: Size3DFloat) -> Size3DFloat {
        Size3DFloat(-size.vector)
    }

    public static func + (lhs: Size3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector + rhs.vector)
    }

    public static func += (lhs: inout Size3DFloat, rhs: Size3DFloat) {
        lhs = Size3DFloat(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Size3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.vector - rhs.vector)
    }

    public static func -= (lhs: inout Size3DFloat, rhs: Size3DFloat) {
        lhs = Size3DFloat(lhs.vector - rhs.vector)
    }

    public static func * (lhs: Float, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs * rhs.vector)
    }

    public static func * (lhs: Size3DFloat, rhs: Float) -> Size3DFloat {
        Size3DFloat(lhs.vector * rhs)
    }

    public static func *= (lhs: inout Size3DFloat, rhs: Float) {
        lhs = Size3DFloat(lhs.vector * rhs)
    }

    public static func / (lhs: Size3DFloat, rhs: Float) -> Size3DFloat {
        Size3DFloat(lhs.vector / rhs)
    }

    public static func /= (lhs: inout Size3DFloat, rhs: Float) {
        lhs = Size3DFloat(lhs.vector / rhs)
    }

    public static func * (lhs: AffineTransform3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(lhs.matrix * simd_float4(rhs.vector.x, rhs.vector.y, rhs.vector.z, 0))
    }

    public static func * (lhs: ProjectiveTransform3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        Size3DFloat(spatialDirection(lhs.matrix, rhs.vector))
    }

    public static func * (lhs: Pose3DFloat, rhs: Size3DFloat) -> Size3DFloat {
        rhs.applying(lhs)
    }

    public static func += (lhs: inout Size3DFloat, rhs: Vector3DFloat) {
        lhs = Size3DFloat(lhs.vector + rhs.vector)
    }

    public static func -= (lhs: inout Size3DFloat, rhs: Vector3DFloat) {
        lhs = Size3DFloat(lhs.vector - rhs.vector)
    }

    public static let one = Size3DFloat(width: 1, height: 1, depth: 1)

    public init(width: Float = 0, height: Float = 0, depth: Float = 0) {
        self.init(simd_float3(width, height, depth))
    }

    public init(_ xyz: simd_float3) {
        self.init()
        vector = xyz
    }

    public init(_ point: Point3DFloat) {
        self.init(width: point.x, height: point.y, depth: point.z)
    }

    public init(_ xyz: Vector3DFloat) {
        self.init(width: xyz.x, height: xyz.y, depth: xyz.z)
    }

    public func unapplying(_ transform: AffineTransform3DFloat) -> Size3DFloat {
        guard let back = transform.inverse else { return Size3DFloat(simd_float3(repeating: .nan)) }
        return back * self
    }

    public func unapplying(_ transform: ProjectiveTransform3DFloat) -> Size3DFloat {
        guard let back = transform.inverse else { return Size3DFloat(simd_float3(repeating: .nan)) }
        return back * self
    }

    public func applying(_ pose: Pose3DFloat) -> Size3DFloat {
        Size3DFloat(simd_act(pose.rotation.quaternion, vector))
    }

    public func unapplying(_ pose: Pose3DFloat) -> Size3DFloat {
        Size3DFloat(simd_act(pose.rotation.quaternion.inverse, vector))
    }

    public func applying(_ scaledPose: ScaledPose3DFloat) -> Size3DFloat {
        Size3DFloat(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale))
    }

    public func unapplying(_ scaledPose: ScaledPose3DFloat) -> Size3DFloat {
        Size3DFloat(simd_act(scaledPose.rotation.quaternion.inverse, vector) / scaledPose.scale)
    }

    public func scaledBy(x: Float = 1, y: Float = 1, z: Float = 1) -> Size3DFloat {
        Size3DFloat(vector * simd_float3(x, y, z))
    }

    public func sheared(_ shear: AxisWithFactors) -> Size3DFloat {
        Size3DFloat(spatialShear(spatialNarrowed(shear)) * vector)
    }

    public var size: Size3DFloat {
        self
    }

    public func contains(anyOf points: [Point3DFloat]) -> Bool {
        points.contains { point in
            simd_reduce_min(point.vector) >= 0 && simd_reduce_min(vector - point.vector) >= 0
        }
    }

    public func intersection(_ other: Size3DFloat) -> Size3DFloat? {
        let shared = Size3DFloat(simd_min(vector, other.vector))
        return shared == Size3DFloat() ? nil : shared
    }

    public static func == (lhs: Size3DFloat, rhs: Size3DFloat) -> Bool {
        lhs.width == rhs.width && lhs.height == rhs.height && lhs.depth == rhs.depth
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Size3DFloatCodingKeys.self)
        try values.encode(width, forKey: .width)
        try values.encode(height, forKey: .height)
        try values.encode(depth, forKey: .depth)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Size3DFloatCodingKeys.self)
        self.init(
            width: try values.decode(Float.self, forKey: .width),
            height: try values.decode(Float.self, forKey: .height),
            depth: try values.decode(Float.self, forKey: .depth))
    }

    public var description: String {
        "(width: \(width), height: \(height), depth: \(depth))"
    }

    public var customMirror: Mirror {
        Mirror(self, children: ["width": width, "height": height, "depth": depth], displayStyle: .struct)
    }

    public init(_ size: Size3D) {
        self.init(width: Float(size.width), height: Float(size.height), depth: Float(size.depth))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(width)
        hasher.combine(height)
        hasher.combine(depth)
    }
}

private enum Size3DFloatCodingKeys: String, CodingKey {
    case width, height, depth
}

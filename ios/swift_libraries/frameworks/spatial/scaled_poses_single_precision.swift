// Poses that also scale, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension ScaledPose3DFloat {
    public func translated(by offset: Vector3DFloat) -> ScaledPose3DFloat {
        ScaledPose3DFloat(position: Point3DFloat(position.vector + offset.vector), rotation: rotation, scale: scale)
    }

    public static func * (lhs: ScaledPose3DFloat, rhs: Pose3DFloat) -> ScaledPose3DFloat {
        lhs.concatenating(rhs)
    }

    public static func * (lhs: ScaledPose3DFloat, rhs: ScaledPose3DFloat) -> ScaledPose3DFloat {
        lhs.concatenating(rhs)
    }

    public static func * (lhs: Pose3DFloat, rhs: ScaledPose3DFloat) -> ScaledPose3DFloat {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout ScaledPose3DFloat, rhs: ScaledPose3DFloat) {
        lhs = lhs.concatenating(rhs)
    }

    public init(position: Point3DFloat = .zero, rotation: Rotation3DFloat, scale: Float = 1) {
        self.init()
        self.position = position
        self.rotation = rotation
        self.scale = scale
    }

    public init(position: simd_float3 = .zero, rotation: simd_quatf, scale: Float = 1) {
        self.init(position: Point3DFloat(position), rotation: Rotation3DFloat(quaternion: rotation), scale: scale)
    }

    public init(
        position: Point3DFloat = .zero, target: Point3DFloat, scale: Float = 1,
        up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)
    ) {
        self.init(position: position, rotation: Rotation3DFloat(eye: position, target: target, up: up), scale: scale)
    }

    public init(forward: Vector3DFloat, scale: Float = 1, up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)) {
        let turn = spatialLook(forward: forward.vector, up: up.vector)
        self.init(position: Point3DFloat(simd_float3()), rotation: Rotation3DFloat(quaternion: turn), scale: scale)
    }

    public init?(transform: AffineTransform3DFloat) {
        self.init(spatialSquare(transform.matrix))
    }

    public init?(transform: ProjectiveTransform3DFloat) {
        self.init(transform.matrix)
    }

    public init?(_ matrix: simd_float4x4) {
        guard let parts = spatialRigid(matrix) else { return nil }
        self.init(
            position: Point3DFloat(parts.position), rotation: Rotation3DFloat(quaternion: parts.rotation),
            scale: parts.scale)
    }

    public var matrix: simd_float4x4 {
        spatialPoseMatrix(position.vector, rotation.quaternion, scale: scale)
    }

    public var inverse: ScaledPose3DFloat {
        let back = rotation.quaternion.inverse
        let place = -simd_act(back, position.vector) / scale
        return ScaledPose3DFloat(
            position: Point3DFloat(place), rotation: Rotation3DFloat(quaternion: back), scale: 1 / scale)
    }

    public func concatenating(_ transform: ScaledPose3DFloat) -> ScaledPose3DFloat {
        let place = simd_act(rotation.quaternion, transform.position.vector * scale) + position.vector
        return ScaledPose3DFloat(
            position: Point3DFloat(place),
            rotation: Rotation3DFloat(quaternion: rotation.quaternion * transform.rotation.quaternion),
            scale: scale * transform.scale)
    }

    public func concatenating(_ transform: Pose3DFloat) -> ScaledPose3DFloat {
        concatenating(ScaledPose3DFloat(position: transform.position, rotation: transform.rotation, scale: 1))
    }

    public static var identity: ScaledPose3DFloat {
        ScaledPose3DFloat(position: Point3DFloat(simd_float3()), rotation: Rotation3DFloat(), scale: 1)
    }

    public func flipped(along axis: Axis3D) -> ScaledPose3DFloat {
        let signs = spatialSigns(axis, like: simd_float3())
        return ScaledPose3DFloat(
            position: Point3DFloat(position.vector * signs),
            rotation: Rotation3DFloat(quaternion: spatialMirrored(rotation.quaternion, signs)), scale: scale)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func rotated(by rotation: Rotation3DFloat) -> ScaledPose3DFloat {
        ScaledPose3DFloat(position: position, rotation: self.rotation.rotated(by: rotation), scale: scale)
    }

    public func rotated(by quaternion: simd_quatf) -> ScaledPose3DFloat {
        ScaledPose3DFloat(position: position, rotation: rotation.rotated(by: quaternion), scale: scale)
    }

    public static func == (lhs: ScaledPose3DFloat, rhs: ScaledPose3DFloat) -> Bool {
        return lhs.position == rhs.position && lhs.rotation == rhs.rotation && lhs.scale == rhs.scale
    }

    public func isApproximatelyEqual(to other: ScaledPose3DFloat, tolerance: Float = sqrt(.ulpOfOne)) -> Bool {
        position.isApproximatelyEqual(to: other.position, tolerance: tolerance)
            && rotation.isApproximatelyEqual(to: other.rotation, tolerance: tolerance)
            && Swift.abs(scale - other.scale) <= tolerance
    }

    public var isIdentity: Bool {
        position.vector == simd_float3() && rotation.quaternion.imag == simd_float3() && scale == 1
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: ScaledPose3DFloatCodingKeys.self)
        try values.encode(position, forKey: .position)
        try values.encode(rotation, forKey: .rotation)
        try values.encode(scale, forKey: .scale)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: ScaledPose3DFloatCodingKeys.self)
        let position = try values.decode(Point3DFloat.self, forKey: .position)
        let rotation = try values.decode(Rotation3DFloat.self, forKey: .rotation)
        let scale = try values.decode(Float.self, forKey: .scale)
        self.init(position: position, rotation: rotation, scale: scale)
    }

    public var description: String {
        "(position: \(position), rotation: \(rotation), scale: \(scale))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["position": position, "rotation": rotation, "scale": scale],
            displayStyle: .struct)
    }

    public init(_ pose: ScaledPose3D) {
        self.init(
            position: Point3DFloat(pose.position), rotation: Rotation3DFloat(pose.rotation), scale: Float(pose.scale))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(position)
        hasher.combine(rotation)
        hasher.combine(scale)
    }
}

private enum ScaledPose3DFloatCodingKeys: String, CodingKey {
    case position, rotation, scale
}

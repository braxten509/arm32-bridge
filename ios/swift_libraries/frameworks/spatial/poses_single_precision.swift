// Poses: a place and a rotation, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Pose3DFloat {
    public func applying(_ transform: ProjectiveTransform3DFloat) -> Pose3DFloat {
        Pose3DFloat(position: transform * position, rotation: rotation.applying(transform))
    }

    public static func * (lhs: Pose3DFloat, rhs: Pose3DFloat) -> Pose3DFloat {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout Pose3DFloat, rhs: Pose3DFloat) {
        lhs = lhs.concatenating(rhs)
    }

    public func concatenating(_ transform: ScaledPose3DFloat) -> ScaledPose3DFloat {
        let place = simd_act(rotation.quaternion, transform.position.vector) + position.vector
        return ScaledPose3DFloat(
            position: Point3DFloat(place),
            rotation: Rotation3DFloat(quaternion: rotation.quaternion * transform.rotation.quaternion),
            scale: transform.scale)
    }

    public init(_ pose: Pose3D) {
        self.init(position: Point3DFloat(pose.position), rotation: Rotation3DFloat(pose.rotation))
    }

    public init(position: Point3DFloat = .zero, rotation: Rotation3DFloat) {
        self.init()
        self.position = position
        self.rotation = rotation
    }

    public init(position: simd_float3 = .zero, rotation: simd_quatf) {
        self.init(position: Point3DFloat(position), rotation: Rotation3DFloat(quaternion: rotation))
    }

    public init(
        position: Point3DFloat = .zero, target: Point3DFloat, up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)
    ) {
        self.init(position: position, rotation: Rotation3DFloat(eye: position, target: target, up: up))
    }

    public init(forward: Vector3DFloat, up: Vector3DFloat = Vector3DFloat(x: 0, y: 1, z: 0)) {
        let turn = spatialLook(forward: forward.vector, up: up.vector)
        self.init(position: Point3DFloat(simd_float3()), rotation: Rotation3DFloat(quaternion: turn))
    }

    public init?(transform: AffineTransform3DFloat) {
        self.init(spatialSquare(transform.matrix))
    }

    public init?(transform: ProjectiveTransform3DFloat) {
        self.init(transform.matrix)
    }

    public init?(_ matrix: simd_float4x4) {
        guard let parts = spatialRigid(matrix), Swift.abs(parts.scale - 1) <= spatialSlack(parts.scale)
        else { return nil }
        self.init(position: Point3DFloat(parts.position), rotation: Rotation3DFloat(quaternion: parts.rotation))
    }

    public var matrix: simd_float4x4 {
        spatialPoseMatrix(position.vector, rotation.quaternion, scale: 1)
    }

    public var inverse: Pose3DFloat {
        let back = rotation.quaternion.inverse
        let place = -simd_act(back, position.vector)
        return Pose3DFloat(position: Point3DFloat(place), rotation: Rotation3DFloat(quaternion: back))
    }

    public func concatenating(_ transform: Pose3DFloat) -> Pose3DFloat {
        let place = simd_act(rotation.quaternion, transform.position.vector) + position.vector
        return Pose3DFloat(
            position: Point3DFloat(place),
            rotation: Rotation3DFloat(quaternion: rotation.quaternion * transform.rotation.quaternion))
    }

    public static var identity: Pose3DFloat {
        Pose3DFloat(position: Point3DFloat(simd_float3()), rotation: Rotation3DFloat())
    }

    public func flipped(along axis: Axis3D) -> Pose3DFloat {
        let signs = spatialSigns(axis, like: simd_float3())
        return Pose3DFloat(
            position: Point3DFloat(position.vector * signs),
            rotation: Rotation3DFloat(quaternion: spatialMirrored(rotation.quaternion, signs)))
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func translated(by offset: Vector3DFloat) -> Pose3DFloat {
        Pose3DFloat(position: Point3DFloat(position.vector + offset.vector), rotation: rotation)
    }

    public func rotated(by rotation: Rotation3DFloat) -> Pose3DFloat {
        Pose3DFloat(position: position, rotation: self.rotation.rotated(by: rotation))
    }

    public func rotated(by quaternion: simd_quatf) -> Pose3DFloat {
        Pose3DFloat(position: position, rotation: rotation.rotated(by: quaternion))
    }

    public static func == (lhs: Pose3DFloat, rhs: Pose3DFloat) -> Bool {
        return lhs.position == rhs.position && lhs.rotation == rhs.rotation
    }

    public func isApproximatelyEqual(to other: Pose3DFloat, tolerance: Float = sqrt(.ulpOfOne)) -> Bool {
        position.isApproximatelyEqual(to: other.position, tolerance: tolerance)
            && rotation.isApproximatelyEqual(to: other.rotation, tolerance: tolerance)
    }

    public var isIdentity: Bool {
        position.vector == simd_float3() && rotation.quaternion.imag == simd_float3()
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Pose3DFloatCodingKeys.self)
        try values.encode(position, forKey: .position)
        try values.encode(rotation, forKey: .rotation)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Pose3DFloatCodingKeys.self)
        let position = try values.decode(Point3DFloat.self, forKey: .position)
        let rotation = try values.decode(Rotation3DFloat.self, forKey: .rotation)
        self.init(position: position, rotation: rotation)
    }

    public var description: String {
        "(position: \(position), rotation: \(rotation))"
    }

    public var customMirror: Mirror {
        return Mirror(
            self, children: ["position": position, "rotation": rotation],
            displayStyle: .struct)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(position)
        hasher.combine(rotation)
    }
}

private enum Pose3DFloatCodingKeys: String, CodingKey {
    case position, rotation
}

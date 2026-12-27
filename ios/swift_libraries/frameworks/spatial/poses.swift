// Poses: a place and a rotation
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Pose3D {
    public func translated(by size: Size3D) -> Pose3D {
        Pose3D(position: Point3D(position.vector + size.vector), rotation: rotation)
    }

    public init?(matrix: simd_double4x4) {
        self.init(matrix)
    }

    public init?(matrix: simd_float4x4) {
        self.init(matrix)
    }

    public func applying(_ transform: ProjectiveTransform3D) -> Pose3D {
        Pose3D(position: transform * position, rotation: rotation.applying(transform))
    }

    public static func * (lhs: Pose3D, rhs: Pose3D) -> Pose3D {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout Pose3D, rhs: Pose3D) {
        lhs = lhs.concatenating(rhs)
    }

    public func concatenating(_ transform: ScaledPose3D) -> ScaledPose3D {
        let place = simd_act(rotation.quaternion, transform.position.vector) + position.vector
        return ScaledPose3D(
            position: Point3D(place),
            rotation: Rotation3D(quaternion: rotation.quaternion * transform.rotation.quaternion),
            scale: transform.scale)
    }

    public init(position: Point3D = .zero, rotation: Rotation3D) {
        self.init()
        self.position = position
        self.rotation = rotation
    }

    public init(position: simd_double3 = .zero, rotation: simd_quatd) {
        self.init(position: Point3D(position), rotation: Rotation3D(quaternion: rotation))
    }

    public init(position: simd_float3 = .zero, rotation: simd_quatf) {
        self.init(
            position: Point3D(Point3DFloat(x: position.x, y: position.y, z: position.z)),
            rotation: Rotation3D(quaternion: rotation))
    }

    public init(position: Point3D = .zero, target: Point3D, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)) {
        self.init(position: position, rotation: Rotation3D(eye: position, target: target, up: up))
    }

    public init(forward: Vector3D, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)) {
        let turn = spatialLook(forward: forward.vector, up: up.vector)
        self.init(position: Point3D(simd_double3()), rotation: Rotation3D(quaternion: turn))
    }

    public init?(transform: AffineTransform3D) {
        self.init(spatialSquare(transform.matrix))
    }

    public init?(transform: ProjectiveTransform3D) {
        self.init(transform.matrix)
    }

    public init?(_ matrix: simd_double4x4) {
        guard let parts = spatialRigid(matrix), Swift.abs(parts.scale - 1) <= spatialSlack(parts.scale)
        else { return nil }
        self.init(position: Point3D(parts.position), rotation: Rotation3D(quaternion: parts.rotation))
    }

    public init?(_ matrix: simd_float4x4) {
        self.init(spatialWidened(matrix))
    }

    public var matrix: simd_double4x4 {
        spatialPoseMatrix(position.vector, rotation.quaternion, scale: 1)
    }

    public var inverse: Pose3D {
        let back = rotation.quaternion.inverse
        let place = -simd_act(back, position.vector)
        return Pose3D(position: Point3D(place), rotation: Rotation3D(quaternion: back))
    }

    public func concatenating(_ transform: Pose3D) -> Pose3D {
        let place = simd_act(rotation.quaternion, transform.position.vector) + position.vector
        return Pose3D(
            position: Point3D(place),
            rotation: Rotation3D(quaternion: rotation.quaternion * transform.rotation.quaternion))
    }

    public static var identity: Pose3D {
        Pose3D(position: Point3D(simd_double3()), rotation: Rotation3D())
    }

    public func flipped(along axis: Axis3D) -> Pose3D {
        let signs = spatialSigns(axis, like: simd_double3())
        return Pose3D(
            position: Point3D(position.vector * signs),
            rotation: Rotation3D(quaternion: spatialMirrored(rotation.quaternion, signs)))
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func translated(by offset: Vector3D) -> Pose3D {
        Pose3D(position: Point3D(position.vector + offset.vector), rotation: rotation)
    }

    public func rotated(by rotation: Rotation3D) -> Pose3D {
        Pose3D(position: position, rotation: self.rotation.rotated(by: rotation))
    }

    public func rotated(by quaternion: simd_quatd) -> Pose3D {
        Pose3D(position: position, rotation: rotation.rotated(by: quaternion))
    }

    public static func == (lhs: Pose3D, rhs: Pose3D) -> Bool {
        return lhs.position == rhs.position && lhs.rotation == rhs.rotation
    }

    public func isApproximatelyEqual(to other: Pose3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        position.isApproximatelyEqual(to: other.position, tolerance: tolerance)
            && rotation.isApproximatelyEqual(to: other.rotation, tolerance: tolerance)
    }

    public var isIdentity: Bool {
        position.vector == simd_double3() && rotation.quaternion.imag == simd_double3()
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: Pose3DCodingKeys.self)
        try values.encode(position, forKey: .position)
        try values.encode(rotation, forKey: .rotation)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: Pose3DCodingKeys.self)
        let position = try values.decode(Point3D.self, forKey: .position)
        let rotation = try values.decode(Rotation3D.self, forKey: .rotation)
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

    public init(_ pose: Pose3DFloat) {
        self.init(position: Point3D(pose.position), rotation: Rotation3D(pose.rotation))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(position)
        hasher.combine(rotation)
    }
}

private enum Pose3DCodingKeys: String, CodingKey {
    case position, rotation
}

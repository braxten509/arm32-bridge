// Poses that also scale
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension ScaledPose3D {
    public static func * (lhs: ScaledPose3D, rhs: Pose3D) -> ScaledPose3D {
        lhs.concatenating(rhs)
    }

    public static func * (lhs: ScaledPose3D, rhs: ScaledPose3D) -> ScaledPose3D {
        lhs.concatenating(rhs)
    }

    public static func * (lhs: Pose3D, rhs: ScaledPose3D) -> ScaledPose3D {
        lhs.concatenating(rhs)
    }

    public static func *= (lhs: inout ScaledPose3D, rhs: ScaledPose3D) {
        lhs = lhs.concatenating(rhs)
    }

    public init(position: Point3D = .zero, rotation: Rotation3D, scale: Double = 1) {
        self.init()
        self.position = position
        self.rotation = rotation
        self.scale = scale
    }

    public init(position: simd_double3 = .zero, rotation: simd_quatd, scale: Double = 1) {
        self.init(position: Point3D(position), rotation: Rotation3D(quaternion: rotation), scale: scale)
    }

    public init(position: simd_float3 = .zero, rotation: simd_quatf, scale: Float = 1) {
        self.init(
            position: Point3D(Point3DFloat(x: position.x, y: position.y, z: position.z)),
            rotation: Rotation3D(quaternion: rotation), scale: Double(scale))
    }

    public init(
        position: Point3D = .zero, target: Point3D, scale: Double = 1, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)
    ) {
        self.init(position: position, rotation: Rotation3D(eye: position, target: target, up: up), scale: scale)
    }

    public init(forward: Vector3D, scale: Double = 1, up: Vector3D = Vector3D(x: 0, y: 1, z: 0)) {
        let turn = spatialLook(forward: forward.vector, up: up.vector)
        self.init(position: Point3D(simd_double3()), rotation: Rotation3D(quaternion: turn), scale: scale)
    }

    public init?(transform: AffineTransform3D) {
        self.init(spatialSquare(transform.matrix))
    }

    public init?(transform: ProjectiveTransform3D) {
        self.init(transform.matrix)
    }

    public init?(_ matrix: simd_double4x4) {
        guard let parts = spatialRigid(matrix) else { return nil }
        self.init(
            position: Point3D(parts.position), rotation: Rotation3D(quaternion: parts.rotation),
            scale: parts.scale)
    }

    public init?(_ matrix: simd_float4x4) {
        self.init(spatialWidened(matrix))
    }

    public var matrix: simd_double4x4 {
        spatialPoseMatrix(position.vector, rotation.quaternion, scale: scale)
    }

    public var inverse: ScaledPose3D {
        let back = rotation.quaternion.inverse
        let place = -simd_act(back, position.vector) / scale
        return ScaledPose3D(
            position: Point3D(place), rotation: Rotation3D(quaternion: back), scale: 1 / scale)
    }

    public func concatenating(_ transform: ScaledPose3D) -> ScaledPose3D {
        let place = simd_act(rotation.quaternion, transform.position.vector * scale) + position.vector
        return ScaledPose3D(
            position: Point3D(place),
            rotation: Rotation3D(quaternion: rotation.quaternion * transform.rotation.quaternion),
            scale: scale * transform.scale)
    }

    public func concatenating(_ transform: Pose3D) -> ScaledPose3D {
        concatenating(ScaledPose3D(position: transform.position, rotation: transform.rotation, scale: 1))
    }

    public static var identity: ScaledPose3D {
        ScaledPose3D(position: Point3D(simd_double3()), rotation: Rotation3D(), scale: 1)
    }

    public func flipped(along axis: Axis3D) -> ScaledPose3D {
        let signs = spatialSigns(axis, like: simd_double3())
        return ScaledPose3D(
            position: Point3D(position.vector * signs),
            rotation: Rotation3D(quaternion: spatialMirrored(rotation.quaternion, signs)), scale: scale)
    }

    public mutating func flip(along axis: Axis3D) {
        self = flipped(along: axis)
    }

    public func translated(by size: Size3D) -> ScaledPose3D {
        ScaledPose3D(position: Point3D(position.vector + size.vector), rotation: rotation, scale: scale)
    }

    public func translated(by offset: Vector3D) -> ScaledPose3D {
        ScaledPose3D(position: Point3D(position.vector + offset.vector), rotation: rotation, scale: scale)
    }

    public func rotated(by rotation: Rotation3D) -> ScaledPose3D {
        ScaledPose3D(position: position, rotation: self.rotation.rotated(by: rotation), scale: scale)
    }

    public func rotated(by quaternion: simd_quatd) -> ScaledPose3D {
        ScaledPose3D(position: position, rotation: rotation.rotated(by: quaternion), scale: scale)
    }

    public static func == (lhs: ScaledPose3D, rhs: ScaledPose3D) -> Bool {
        return lhs.position == rhs.position && lhs.rotation == rhs.rotation && lhs.scale == rhs.scale
    }

    public func isApproximatelyEqual(to other: ScaledPose3D, tolerance: Double = sqrt(.ulpOfOne)) -> Bool {
        position.isApproximatelyEqual(to: other.position, tolerance: tolerance)
            && rotation.isApproximatelyEqual(to: other.rotation, tolerance: tolerance)
            && Swift.abs(scale - other.scale) <= tolerance
    }

    public var isIdentity: Bool {
        position.vector == simd_double3() && rotation.quaternion.imag == simd_double3() && scale == 1
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: ScaledPose3DCodingKeys.self)
        try values.encode(position, forKey: .position)
        try values.encode(rotation, forKey: .rotation)
        try values.encode(scale, forKey: .scale)
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: ScaledPose3DCodingKeys.self)
        let position = try values.decode(Point3D.self, forKey: .position)
        let rotation = try values.decode(Rotation3D.self, forKey: .rotation)
        let scale = try values.decode(Double.self, forKey: .scale)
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

    public init(_ pose: ScaledPose3DFloat) {
        self.init(
            position: Point3D(pose.position), rotation: Rotation3D(pose.rotation), scale: Double(pose.scale))
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(position)
        hasher.combine(rotation)
        hasher.combine(scale)
    }
}

private enum ScaledPose3DCodingKeys: String, CodingKey {
    case position, rotation, scale
}

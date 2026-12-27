// Vectors in three dimensions
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Vector3D {
    public static func + (lhs: Point3D, rhs: Vector3D) -> Point3D {
        Point3D(lhs.vector + rhs.vector)
    }

    public static func + (lhs: Vector3D, rhs: Point3D) -> Point3D {
        Point3D(lhs.vector + rhs.vector)
    }

    public static func - (lhs: Point3D, rhs: Vector3D) -> Point3D {
        Point3D(lhs.vector - rhs.vector)
    }

    public static func - (lhs: Vector3D, rhs: Point3D) -> Point3D {
        Point3D(lhs.vector - rhs.vector)
    }

    public static func * (lhs: AffineTransform3D, rhs: Vector3D) -> Vector3D {
        rhs.applying(lhs)
    }

    public static func * (lhs: ProjectiveTransform3D, rhs: Vector3D) -> Vector3D {
        rhs.applying(lhs)
    }

    public static func * (lhs: Pose3D, rhs: Vector3D) -> Vector3D {
        rhs.applying(lhs)
    }

    public init(_ coords: SphericalCoordinates3D) {
        self.init(spatialCartesian(coords.radius, coords.inclination.radians, coords.azimuth.radians))
    }

    public init(_ source: simd_packed_double4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public init(_ axis: RotationAxis3D) {
        self.init(x: axis.x, y: axis.y, z: axis.z)
    }

    public func applying(_ transform: AffineTransform3D) -> Vector3D {
        Vector3D(transform.matrix * simd_double4(vector.x, vector.y, vector.z, 0))
    }

    public func applying(_ transform: ProjectiveTransform3D) -> Vector3D {
        Vector3D(spatialDirection(transform.matrix, vector))
    }

    public func unapplying(_ transform: AffineTransform3D) -> Vector3D {
        guard let back = transform.inverse else { return Vector3D(simd_double3(repeating: .nan)) }
        return applying(back)
    }

    public func unapplying(_ transform: ProjectiveTransform3D) -> Vector3D {
        guard let back = transform.inverse else { return Vector3D(simd_double3(repeating: .nan)) }
        return applying(back)
    }

    public func applying(_ pose: Pose3D) -> Vector3D {
        Vector3D(simd_act(pose.rotation.quaternion, vector))
    }

    public func unapplying(_ pose: Pose3D) -> Vector3D {
        Vector3D(simd_act(pose.rotation.quaternion.inverse, vector))
    }

    public func applying(_ scaledPose: ScaledPose3D) -> Vector3D {
        Vector3D(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale))
    }

    public func unapplying(_ scaledPose: ScaledPose3D) -> Vector3D {
        Vector3D(simd_act(scaledPose.rotation.quaternion.inverse, vector) / scaledPose.scale)
    }

    public func rotated(by rotation: Rotation3D) -> Vector3D {
        Vector3D(simd_act(rotation.quaternion, vector))
    }

    public func rotated(by quaternion: simd_quatd) -> Vector3D {
        Vector3D(simd_act(quaternion, vector))
    }

    public func rotation(to other: Vector3D) -> Rotation3D {
        let from = simd_length(vector)
        let to = simd_length(other.vector)
        if from == 0 || to == 0 { return Rotation3D() }
        return Rotation3D(quaternion: simd_quatd(from: vector / from, to: other.vector / to))
    }

    public func sheared(_ shear: AxisWithFactors) -> Vector3D {
        Vector3D(spatialShear(shear) * vector)
    }

    public init(_ vector: Vector3DFloat) {
        self.init(x: Double(vector.x), y: Double(vector.y), z: Double(vector.z))
    }
}

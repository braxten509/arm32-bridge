// Points in three dimensions
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Point3D {
    public func translated(by size: Size3D) -> Point3D {
        Point3D(vector + size.vector)
    }

    public mutating func clamp(to rect: Rect3D) {
        let low = simd_double3(rect.minX, rect.minY, rect.minZ)
        let high = simd_double3(rect.maxX, rect.maxY, rect.maxZ)
        vector = simd_clamp(vector, low, high)
    }

    public func applying(_ pose: Pose3D) -> Point3D {
        Point3D(simd_act(pose.rotation.quaternion, vector) + pose.position.vector)
    }

    public func unapplying(_ pose: Pose3D) -> Point3D {
        Point3D(simd_act(pose.rotation.quaternion.inverse, vector - pose.position.vector))
    }

    public func applying(_ scaledPose: ScaledPose3D) -> Point3D {
        Point3D(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale) + scaledPose.position.vector)
    }

    public func unapplying(_ pose: ScaledPose3D) -> Point3D {
        Point3D(simd_act(pose.rotation.quaternion.inverse, vector - pose.position.vector) / pose.scale)
    }

    public static func * (lhs: AffineTransform3D, rhs: Point3D) -> Point3D {
        Point3D(lhs.matrix * simd_double4(rhs.vector.x, rhs.vector.y, rhs.vector.z, 1))
    }

    public static func * (lhs: ProjectiveTransform3D, rhs: Point3D) -> Point3D {
        Point3D(spatialProjected(lhs.matrix, rhs.vector))
    }

    public static func * (lhs: Pose3D, rhs: Point3D) -> Point3D {
        rhs.applying(lhs)
    }

    public init(_ coords: SphericalCoordinates3D) {
        self.init(spatialCartesian(coords.radius, coords.inclination.radians, coords.azimuth.radians))
    }

    public init(_ source: simd_packed_double4) {
        self.init(x: source.x, y: source.y, z: source.z)
    }

    public init(_ point: Point3DFloat) {
        self.init(x: Double(point.x), y: Double(point.y), z: Double(point.z))
    }
}

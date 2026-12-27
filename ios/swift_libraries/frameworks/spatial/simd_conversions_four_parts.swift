// Turns Spatial values into four part vectors.
//
// Used by games written in Swift.
// Uses the C value types of Spatial and Swift's vector and matrix types.
//
// Main parts, in order: single precision, double precision.

import Foundation
import simd
@_exported import Spatial

extension SIMD4 where Scalar == Float {
    public init(_ point: Point3DFloat) {
        self.init(point.vector.x, point.vector.y, point.vector.z, 1)
    }

    public init(_ vector: Vector3DFloat) {
        self.init(vector.vector.x, vector.vector.y, vector.vector.z, 0)
    }

    public init(_ size: Size3DFloat) {
        self.init(size.vector.x, size.vector.y, size.vector.z, 0)
    }

    public init(_ point: SphericalCoordinates3DFloat) {
        self.init(point.radius, point.inclination.radians, point.azimuth.radians, 0)
    }

    public init(_ point: Rotation3DFloat) {
        self = point.quaternion.vector
    }

    public init(_ point: RotationAxis3DFloat) {
        self.init(point.vector.x, point.vector.y, point.vector.z, 0)
    }
}

extension SIMD4 where Scalar == Double {
    public init(_ point: Point3D) {
        self.init(point.vector.x, point.vector.y, point.vector.z, 1)
    }

    public init(_ vector: Vector3D) {
        self.init(vector.vector.x, vector.vector.y, vector.vector.z, 0)
    }

    public init(_ size: Size3D) {
        self.init(size.vector.x, size.vector.y, size.vector.z, 0)
    }

    public init(_ point: SphericalCoordinates3D) {
        self.init(point.radius, point.inclination.radians, point.azimuth.radians, 0)
    }

    public init(_ point: Rotation3D) {
        self = point.quaternion.vector
    }

    public init(_ point: RotationAxis3D) {
        self.init(point.vector.x, point.vector.y, point.vector.z, 0)
    }
}

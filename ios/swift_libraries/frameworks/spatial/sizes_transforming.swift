// Sizes in three dimensions
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Size3D {
    public static func * (lhs: AffineTransform3D, rhs: Size3D) -> Size3D {
        Size3D(lhs.matrix * simd_double4(rhs.vector.x, rhs.vector.y, rhs.vector.z, 0))
    }

    public static func * (lhs: ProjectiveTransform3D, rhs: Size3D) -> Size3D {
        Size3D(spatialDirection(lhs.matrix, rhs.vector))
    }

    public static func * (lhs: Pose3D, rhs: Size3D) -> Size3D {
        rhs.applying(lhs)
    }

    public init(_ source: simd_packed_double4) {
        self.init(width: source.x, height: source.y, depth: source.z)
    }

    public func unapplying(_ transform: AffineTransform3D) -> Size3D {
        guard let back = transform.inverse else { return Size3D(simd_double3(repeating: .nan)) }
        return back * self
    }

    public func unapplying(_ transform: ProjectiveTransform3D) -> Size3D {
        guard let back = transform.inverse else { return Size3D(simd_double3(repeating: .nan)) }
        return back * self
    }

    public func applying(_ pose: Pose3D) -> Size3D {
        Size3D(simd_act(pose.rotation.quaternion, vector))
    }

    public func unapplying(_ pose: Pose3D) -> Size3D {
        Size3D(simd_act(pose.rotation.quaternion.inverse, vector))
    }

    public func applying(_ scaledPose: ScaledPose3D) -> Size3D {
        Size3D(simd_act(scaledPose.rotation.quaternion, vector * scaledPose.scale))
    }

    public func unapplying(_ scaledPose: ScaledPose3D) -> Size3D {
        Size3D(simd_act(scaledPose.rotation.quaternion.inverse, vector) / scaledPose.scale)
    }

    public func sheared(_ shear: AxisWithFactors) -> Size3D {
        Size3D(spatialShear(shear) * vector)
    }

    public init(_ size: Size3DFloat) {
        self.init(width: Double(size.width), height: Double(size.height), depth: Double(size.depth))
    }
}

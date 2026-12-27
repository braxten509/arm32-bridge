// Rotations given as three turns
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension EulerAngles {
    public init(_ x: Angle2D, _ y: Angle2D, _ z: Angle2D, order: EulerAngles.Order) {
        self.init(x: x, y: y, z: z, order: order)
    }

    public init(angles: simd_float3, order: EulerAngles.Order) {
        self.init()
        self.angles = simd_double3(Double(angles.x), Double(angles.y), Double(angles.z))
        self.order = order
    }

    public init(x: Angle2D, y: Angle2D, z: Angle2D, order: EulerAngles.Order) {
        self.init()
        angles = simd_double3(x.radians, y.radians, z.radians)
        self.order = order
    }
}

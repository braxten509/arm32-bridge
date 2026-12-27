// Rotations given as three turns, in single precision
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension EulerAnglesFloat {
    public init(x: Angle2DFloat, y: Angle2DFloat, z: Angle2DFloat, order: EulerAngles.Order) {
        self.init()
        angles = simd_float3(x.radians, y.radians, z.radians)
        self.order = order
    }
}

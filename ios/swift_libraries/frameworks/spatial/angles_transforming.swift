// Angles kept in radians
//
// Used by games that place things in three dimensions.
// Uses the C value types of Spatial and Swift's vector types.
//
// Main parts, in order: building, math, transforms, comparing and coding.

import Foundation
import simd
@_exported import Spatial

extension Angle2D {
    public init(_ angle: Angle2DFloat) {
        self.init(radians: Double(angle.radians))
    }
}

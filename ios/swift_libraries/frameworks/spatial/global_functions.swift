// The functions on angles and rotations that belong to no type.
//
// Used by games written in Swift.
// Uses the C value types of Spatial and Swift's vector and matrix types.
//
// Main parts, in order: double precision, single precision, turning a value by a rotation.

import Foundation
import simd
@_exported import Spatial

public func cos(_ angle: Angle2D) -> Double { Swift._cos(angle.radians) }

public func sin(_ angle: Angle2D) -> Double { Swift._sin(angle.radians) }

public func tan(_ angle: Angle2D) -> Double { Foundation.tan(angle.radians) }

public func cosh(_ angle: Angle2D) -> Double { Foundation.cosh(angle.radians) }

public func sinh(_ angle: Angle2D) -> Double { Foundation.sinh(angle.radians) }

public func tanh(_ angle: Angle2D) -> Double { Foundation.tanh(angle.radians) }

public func cos(_ angle: Angle2DFloat) -> Float { Foundation.cos(angle.radians) }

public func sin(_ angle: Angle2DFloat) -> Float { Foundation.sin(angle.radians) }

public func tan(_ angle: Angle2DFloat) -> Float { Foundation.tan(angle.radians) }

public func cosh(_ angle: Angle2DFloat) -> Float { Foundation.cosh(angle.radians) }

public func sinh(_ angle: Angle2DFloat) -> Float { Foundation.sinh(angle.radians) }

public func tanh(_ angle: Angle2DFloat) -> Float { Foundation.tanh(angle.radians) }

public func * <T>(lhs: Rotation3D, rhs: T) -> T where T: Rotatable3D {
    rhs.rotated(by: lhs)
}

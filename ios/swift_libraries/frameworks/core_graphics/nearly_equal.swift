// Compares CoreGraphics numbers and shapes while forgiving tiny rounding differences.
//
// Used by code compiled into apps that calls these helpers by name.
// Uses only the stored numbers.
//
// Main parts, in order: numbers, points, sizes, vectors, rectangles, and the range of finite numbers.

@_exported import CoreGraphics

@usableFromInline
internal let finity: Range<CGFloat> = -CGFloat.greatestFiniteMagnitude..<CGFloat.greatestFiniteMagnitude

private var closeEnough: CGFloat { CGFloat.ulpOfOne.squareRoot() }

private func near(_ left: CGFloat, _ right: CGFloat, _ tolerance: CGFloat) -> Bool {
    left == right || abs(left - right) <= tolerance
}

@_cdecl("CGFloatNearlyEqualToFloatWithTolerance")
@usableFromInline
internal func CGFloatNearlyEqualToFloatWithTolerance(_ lhs: CGFloat, _ rhs: CGFloat, _ tolerance: CGFloat) -> Bool {
    near(lhs, rhs, tolerance)
}

@_cdecl("CGFloatNearlyEqualToFloat")
@usableFromInline
internal func CGFloatNearlyEqualToFloat(_ lhs: CGFloat, _ rhs: CGFloat) -> Bool {
    near(lhs, rhs, closeEnough)
}

@_cdecl("CGPointNearlyEqualToPointWithTolerance")
@usableFromInline
internal func CGPointNearlyEqualToPointWithTolerance(_ lhs: CGPoint, _ rhs: CGPoint, _ tolerance: CGFloat) -> Bool {
    near(lhs.x, rhs.x, tolerance) && near(lhs.y, rhs.y, tolerance)
}

@_cdecl("CGPointNearlyEqualToPoint")
@usableFromInline
internal func CGPointNearlyEqualToPoint(_ lhs: CGPoint, _ rhs: CGPoint) -> Bool {
    near(lhs.x, rhs.x, closeEnough) && near(lhs.y, rhs.y, closeEnough)
}

@_cdecl("CGSizeNearlyEqualToSizeWithTolerance")
@usableFromInline
internal func CGSizeNearlyEqualToSizeWithTolerance(_ lhs: CGSize, _ rhs: CGSize, _ tolerance: CGFloat) -> Bool {
    near(lhs.width, rhs.width, tolerance) && near(lhs.height, rhs.height, tolerance)
}

@_cdecl("CGSizeNearlyEqualToSize")
@usableFromInline
internal func CGSizeNearlyEqualToSize(_ lhs: CGSize, _ rhs: CGSize) -> Bool {
    near(lhs.width, rhs.width, closeEnough) && near(lhs.height, rhs.height, closeEnough)
}

@_cdecl("CGVectorNearlyEqualToVectorWithTolerance")
@usableFromInline
internal func CGVectorNearlyEqualToVectorWithTolerance(
    _ lhs: CGVector, _ rhs: CGVector, _ tolerance: CGFloat
) -> Bool {
    near(lhs.dx, rhs.dx, tolerance) && near(lhs.dy, rhs.dy, tolerance)
}

@_cdecl("CGVectorNearlyEqualToVector")
@usableFromInline
internal func CGVectorNearlyEqualToVector(_ lhs: CGVector, _ rhs: CGVector) -> Bool {
    near(lhs.dx, rhs.dx, closeEnough) && near(lhs.dy, rhs.dy, closeEnough)
}

@_cdecl("CGRectNearlyEqualToRectWithTolerance")
@usableFromInline
internal func CGRectNearlyEqualToRectWithTolerance(_ lhs: CGRect, _ rhs: CGRect, _ tolerance: CGFloat) -> Bool {
    CGPointNearlyEqualToPointWithTolerance(lhs.origin, rhs.origin, tolerance)
        && CGSizeNearlyEqualToSizeWithTolerance(lhs.size, rhs.size, tolerance)
}

@_cdecl("CGRectNearlyEqualToRect")
@usableFromInline
internal func CGRectNearlyEqualToRect(_ lhs: CGRect, _ rhs: CGRect) -> Bool {
    CGPointNearlyEqualToPoint(lhs.origin, rhs.origin) && CGSizeNearlyEqualToSize(lhs.size, rhs.size)
}

// Combines, simplifies and takes apart paths.
//
// Used by games that build shapes out of other shapes.
// Uses CoreGraphics' C path calls, reached by their C names.
//
// Main parts, in order: the C calls, combining, simplifying, and separating.

@_exported import CoreGraphics

@_silgen_name("CGPathCreateCopyByUnioningPath")
private func libraryUnion(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyByIntersectingPath")
private func libraryIntersection(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyBySubtractingPath")
private func librarySubtraction(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyBySymmetricDifferenceOfPath")
private func librarySymmetricDifference(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyOfLineBySubtractingPath")
private func libraryLineSubtraction(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyOfLineByIntersectingPath")
private func libraryLineIntersection(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyByNormalizing")
private func libraryNormalized(_ path: CGPath, _ evenOdd: Bool) -> Unmanaged<CGPath>

@_silgen_name("CGPathCreateCopyByFlattening")
private func libraryFlattened(_ path: CGPath, _ threshold: CGFloat) -> Unmanaged<CGPath>

@_silgen_name("CGPathIntersectsPath")
private func libraryIntersects(_ path: CGPath, _ other: CGPath, _ evenOdd: Bool) -> Bool

@_silgen_name("CGPathCreateSeparateComponents")
private func librarySeparated(_ path: CGPath, _ evenOdd: Bool) -> Unmanaged<AnyObject>

extension CGPath {
    public func union(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        libraryUnion(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func intersection(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        libraryIntersection(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func subtracting(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        librarySubtraction(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func symmetricDifference(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        librarySymmetricDifference(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func lineSubtracting(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        libraryLineSubtraction(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func lineIntersection(_ other: CGPath, using rule: CGPathFillRule = .winding) -> CGPath {
        libraryLineIntersection(self, other, rule == .evenOdd).takeRetainedValue()
    }

    public func normalized(using rule: CGPathFillRule = .winding) -> CGPath {
        libraryNormalized(self, rule == .evenOdd).takeRetainedValue()
    }

    public func flattened(threshold: CGFloat) -> CGPath {
        libraryFlattened(self, threshold).takeRetainedValue()
    }

    public func intersects(_ other: CGPath, using rule: CGPathFillRule = .winding) -> Bool {
        libraryIntersects(self, other, rule == .evenOdd)
    }

    public func componentsSeparated(using rule: CGPathFillRule = .winding) -> [CGPath] {
        let parts = librarySeparated(self, rule == .evenOdd).takeRetainedValue()
        return parts as! [CGPath]
    }
}

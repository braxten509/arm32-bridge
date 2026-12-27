// Swift properties and operations on CoreGraphics geometry values and transforms.
//
// Used by UIKit, Accelerate, WebKit, SwiftUI, and games working with rectangles, points, sizes, and transforms.
// Uses the public C geometry and affine-transform functions in CoreGraphics.
//
// Main parts, in order: rectangle properties and operations, point and size transforms, and affine transforms.

@_exported import CoreGraphics

extension CGRect {
    public static var null: CGRect { CGRectNull }
    public static var infinite: CGRect { CGRectInfinite }

    public var minX: CGFloat { CGRectGetMinX(self) }
    public var midX: CGFloat { CGRectGetMidX(self) }
    public var maxX: CGFloat { CGRectGetMaxX(self) }
    public var minY: CGFloat { CGRectGetMinY(self) }
    public var midY: CGFloat { CGRectGetMidY(self) }
    public var maxY: CGFloat { CGRectGetMaxY(self) }
    public var width: CGFloat { CGRectGetWidth(self) }
    public var height: CGFloat { CGRectGetHeight(self) }

    public var standardized: CGRect { CGRectStandardize(self) }
    public var isEmpty: Bool { CGRectIsEmpty(self) }
    public var isNull: Bool { CGRectIsNull(self) }
    public var isInfinite: Bool { CGRectIsInfinite(self) }
    public var integral: CGRect { CGRectIntegral(self) }
    public var dictionaryRepresentation: CFDictionary { CGRectCreateDictionaryRepresentation(self) }

    public func insetBy(dx deltaX: CGFloat, dy deltaY: CGFloat) -> CGRect {
        CGRectInset(self, deltaX, deltaY)
    }

    public func offsetBy(dx deltaX: CGFloat, dy deltaY: CGFloat) -> CGRect {
        CGRectOffset(self, deltaX, deltaY)
    }

    public func union(_ other: CGRect) -> CGRect { CGRectUnion(self, other) }
    public func intersection(_ other: CGRect) -> CGRect { CGRectIntersection(self, other) }
    public func contains(_ point: CGPoint) -> Bool { CGRectContainsPoint(self, point) }
    public func contains(_ rectangle: CGRect) -> Bool { CGRectContainsRect(self, rectangle) }
    public func intersects(_ rectangle: CGRect) -> Bool { CGRectIntersectsRect(self, rectangle) }
    public func applying(_ transform: CGAffineTransform) -> CGRect { CGRectApplyAffineTransform(self, transform) }
}

extension CGPoint {
    public var dictionaryRepresentation: CFDictionary { CGPointCreateDictionaryRepresentation(self) }
    public func applying(_ transform: CGAffineTransform) -> CGPoint { CGPointApplyAffineTransform(self, transform) }
}

extension CGSize {
    public var dictionaryRepresentation: CFDictionary { CGSizeCreateDictionaryRepresentation(self) }
    public func applying(_ transform: CGAffineTransform) -> CGSize { CGSizeApplyAffineTransform(self, transform) }
}

extension CGAffineTransform {
    public var isIdentity: Bool { CGAffineTransformIsIdentity(self) }

    public init(translationX x: CGFloat, y: CGFloat) { self = CGAffineTransformMakeTranslation(x, y) }
    public init(scaleX x: CGFloat, y: CGFloat) { self = CGAffineTransformMakeScale(x, y) }
    public init(rotationAngle angle: CGFloat) { self = CGAffineTransformMakeRotation(angle) }

    public func translatedBy(x: CGFloat, y: CGFloat) -> CGAffineTransform {
        CGAffineTransformTranslate(self, x, y)
    }

    public func scaledBy(x: CGFloat, y: CGFloat) -> CGAffineTransform {
        CGAffineTransformScale(self, x, y)
    }

    public func rotated(by angle: CGFloat) -> CGAffineTransform { CGAffineTransformRotate(self, angle) }
    public func inverted() -> CGAffineTransform { CGAffineTransformInvert(self) }
    public func concatenating(_ other: CGAffineTransform) -> CGAffineTransform { CGAffineTransformConcat(self, other) }
}


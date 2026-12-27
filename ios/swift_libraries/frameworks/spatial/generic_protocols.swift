// The protocols that are generic over the number type of a spatial value.
//
// Used by games that write code over both precisions.
// Uses the spatial types.
//
// Main parts, in order: the shared types, shapes, moving, scaling, rotating, shearing, transforms, volumes.

import Foundation
import simd
@_exported import Spatial

public protocol SpatialTypeProtocol<Scalar>: Decodable, Encodable, Equatable {
    associatedtype Scalar: Numeric where Scalar == AffineTransform.Scalar, AffineTransform.Scalar == Point.Scalar,
        Point.Scalar == Pose.Scalar, Pose.Scalar == ProjectiveTransform.Scalar,
        ProjectiveTransform.Scalar == Rect.Scalar, Rect.Scalar == Rotation.Scalar, Rotation.Scalar == Size.Scalar,
        Size.Scalar == Vector.Scalar
    associatedtype AffineTransform: Transform3DProtocol
    associatedtype ProjectiveTransform: Transform3DProtocol
    associatedtype Pose: Rotatable3DProtocol, Translatable3DProtocol
    associatedtype Rect: Primitive3DProtocol
    associatedtype Vector: Primitive3DProtocol
    associatedtype Point: Primitive3DProtocol
    associatedtype Size: Primitive3DProtocol
    associatedtype Rotation: Rotatable3DProtocol
    associatedtype Quaternion
    associatedtype AxisEnumeration
}

public protocol Primitive3DProtocol<Scalar>: Rotatable3DProtocol {
    static var zero: Self { get }
    static var infinity: Self { get }
    var isZero: Bool { get }
    var isFinite: Bool { get }
    var isNaN: Bool { get }
    func applying(_ transform: Self.AffineTransform) -> Self
    func applying(_ transform: Self.ProjectiveTransform) -> Self
    func applying(_ pose: Self.Pose) -> Self
    mutating func apply(_ transform: Self.AffineTransform)
    mutating func apply(_ transform: Self.ProjectiveTransform)
    mutating func apply(_ pose: Self.Pose)
    func unapplying(_ transform: Self.AffineTransform) -> Self
    mutating func unapply(_ transform: Self.AffineTransform)
    func unapplying(_ transform: Self.ProjectiveTransform) -> Self
    func unapplying(_ pose: Self.Pose) -> Self
    mutating func unapply(_ transform: Self.ProjectiveTransform)
    mutating func unapply(_ pose: Self.Pose)
}

extension Primitive3DProtocol where Self.Scalar == Float {
    public mutating func apply(_ transform: Self.AffineTransform) { self = applying(transform) }
    public mutating func apply(_ transform: Self.ProjectiveTransform) { self = applying(transform) }
    public mutating func apply(_ pose: Self.Pose) { self = applying(pose) }
    public mutating func unapply(_ transform: Self.AffineTransform) { self = unapplying(transform) }
    public mutating func unapply(_ transform: Self.ProjectiveTransform) { self = unapplying(transform) }
    public mutating func unapply(_ pose: Self.Pose) { self = unapplying(pose) }
}

public protocol ClampableWithinRectProtocol<Scalar>: SpatialTypeProtocol {
    func clamped(to rect: Self.Rect) -> Self
    mutating func clamp(to rect: Self.Rect)
}

extension ClampableWithinRectProtocol where Self.Scalar == Float {
    @inlinable public mutating func clamp(to rect: Self.Rect) { self = clamped(to: rect) }
}

public protocol Translatable3DProtocol<Scalar>: SpatialTypeProtocol {
    func translated(by vector: Self.Vector) -> Self
    mutating func translate(by vector: Self.Vector)
}

extension Translatable3DProtocol where Self.Scalar == Float {
    // Each type brings its own translation; this only lets generic code reach it.
    @inlinable public func translated(by vector: Self.Vector) -> Self { return translated(by: vector) }
    @inlinable public mutating func translate(by vector: Self.Vector) { self = translated(by: vector) }
}

public protocol Scalable3DProtocol<Scalar>: SpatialTypeProtocol {
    func scaledBy(x: Self.Scalar, y: Self.Scalar, z: Self.Scalar) -> Self
    mutating func scaleBy(x: Self.Scalar, y: Self.Scalar, z: Self.Scalar)
    func scaled(by size: Self.Size) -> Self
    mutating func scale(by size: Self.Size)
    func uniformlyScaled(by scale: Self.Scalar) -> Self
    mutating func uniformlyScale(by scale: Self.Scalar)
}

extension Scalable3DProtocol where Self.Scalar == Float {
    public mutating func scaleBy(x: Self.Scalar = 1, y: Self.Scalar = 1, z: Self.Scalar = 1) {
        self = scaledBy(x: x, y: y, z: z)
    }

    public mutating func scale(by scale: Self.Size) { self = scaled(by: scale) }
    public mutating func uniformlyScale(by scale: Self.Scalar) { self = uniformlyScaled(by: scale) }
}

public protocol Rotatable3DProtocol<Scalar>: SpatialTypeProtocol {
    func rotated(by rotation: Self.Rotation) -> Self
    mutating func rotate(by rotation: Self.Rotation)
    func rotated(by quaternion: Self.Quaternion) -> Self
    mutating func rotate(by quaternion: Self.Quaternion)
}

extension Rotatable3DProtocol where Self.Scalar == Float {
    public mutating func rotate(by rotation: Self.Rotation) { self = rotated(by: rotation) }
    public mutating func rotate(by rotation: Self.Quaternion) { self = rotated(by: rotation) }

    @inlinable public static func * (lhs: Self.Rotation, rhs: Self) -> Self {
        return rhs.rotated(by: lhs)
    }
}

public protocol Shearable3DProtocol<Scalar>: SpatialTypeProtocol {
    func sheared(_ shear: Self.AxisEnumeration) -> Self
    mutating func shear(_ shear: Self.AxisEnumeration)
}

extension Shearable3DProtocol where Self.Scalar == Float {
    public mutating func shear(_ shear: Self.AxisEnumeration) { self = sheared(shear) }

    @usableFromInline
    internal func _shear(
        shearFunc: (Self, Axis3D, Float, Float) -> Self, shear: AxisWithFactorsFloat
    ) -> Self {
        switch shear {
        case .xAxis(let yShearFactor, let zShearFactor): return shearFunc(self, .x, yShearFactor, zShearFactor)
        case .yAxis(let xShearFactor, let zShearFactor): return shearFunc(self, .y, xShearFactor, zShearFactor)
        case .zAxis(let xShearFactor, let yShearFactor): return shearFunc(self, .z, xShearFactor, yShearFactor)
        }
    }
}

public protocol Transform3DProtocol: SpatialTypeProtocol {
    init(shear: Self.AxisEnumeration)
    init(scale: Self.Size)
    init(rotation: Self.Rotation)
    init(translation: Self.Vector)
    init(scale: Self.Size, rotation: Self.Rotation, translation: Self.Vector)
    var isIdentity: Bool { get }
    static var identity: Self { get }
    var isTranslation: Bool { get }
    var isUniform: Bool { get }
    func isUniform(overDimensions: Dimension3DSet) -> Bool
    var isRectilinear: Bool { get }
    func concatenating(_ transform: Self) -> Self
    var inverse: Self? { get }
    func isApproximatelyEqual(to other: Self, tolerance: Self.Scalar) -> Bool
    var translation: Self.Vector { get set }
    var rotation: Self.Rotation? { get }
    mutating func flip(along axis: Axis3D)
    func flipped(along axis: Axis3D) -> Self
}

public protocol VolumetricProtocol<Scalar>: SpatialTypeProtocol {
    var size: Self.Size { get }
    func contains(_ other: Self) -> Bool
    func contains(point: Self.Point) -> Bool
    func union(_ other: Self) -> Self
    func intersection(_ other: Self) -> Self?
    mutating func formIntersection(_ other: Self)
    mutating func formUnion(_ other: Self)
    func contains(anyOf points: [Self.Point]) -> Bool
}

extension VolumetricProtocol where Self.Scalar == Float {
    public mutating func formIntersection(_ other: Self) {
        if let shared = intersection(other) { self = shared }
    }

    public mutating func formUnion(_ other: Self) { self = union(other) }
}

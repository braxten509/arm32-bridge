// The protocols shared by the double precision spatial types, and what follows from their requirements.
//
// Used by games that write code over several spatial types.
// Uses the spatial types.
//
// Main parts, in order: basic shapes, moving, scaling, rotating, shearing, volumes.

import Foundation
import simd
@_exported import Spatial

public protocol Primitive3D: Decodable, Encodable, Equatable {
    static var zero: Self { get }
    static var infinity: Self { get }
    var isZero: Bool { get }
    var isFinite: Bool { get }
    var isNaN: Bool { get }
    func applying(_ transform: AffineTransform3D) -> Self
    func applying(_ transform: ProjectiveTransform3D) -> Self
    func applying(_ pose: Pose3D) -> Self
    mutating func apply(_ transform: AffineTransform3D)
    mutating func apply(_ transform: ProjectiveTransform3D)
    mutating func apply(_ pose: Pose3D)
    func unapplying(_ transform: AffineTransform3D) -> Self
    mutating func unapply(_ transform: AffineTransform3D)
    func unapplying(_ transform: ProjectiveTransform3D) -> Self
    func unapplying(_ pose: Pose3D) -> Self
    mutating func unapply(_ transform: ProjectiveTransform3D)
    mutating func unapply(_ pose: Pose3D)
}

extension Primitive3D {
    public mutating func apply(_ transform: AffineTransform3D) { self = applying(transform) }
    public mutating func apply(_ transform: ProjectiveTransform3D) { self = applying(transform) }
    public mutating func apply(_ pose: Pose3D) { self = applying(pose) }
    public mutating func unapply(_ transform: AffineTransform3D) { self = unapplying(transform) }
    public mutating func unapply(_ transform: ProjectiveTransform3D) { self = unapplying(transform) }
    public mutating func unapply(_ pose: Pose3D) { self = unapplying(pose) }
}

public protocol Translatable3D {
    func translated(by size: Size3D) -> Self
    mutating func translate(by size: Size3D)
    func translated(by vector: Vector3D) -> Self
    mutating func translate(by vector: Vector3D)
}

extension Translatable3D {
    @inlinable public mutating func translate(by size: Size3D) { self = translated(by: size) }
    @inlinable public func translated(by vector: Vector3D) -> Self { return translated(by: Size3D(vector)) }
    @inlinable public mutating func translate(by vector: Vector3D) { self = translated(by: vector) }
}

public protocol Scalable3D {
    func scaledBy(x: Double, y: Double, z: Double) -> Self
    mutating func scaleBy(x: Double, y: Double, z: Double)
    func scaled(by size: Size3D) -> Self
    mutating func scale(by size: Size3D)
    func uniformlyScaled(by scale: Double) -> Self
    mutating func uniformlyScale(by scale: Double)
}

extension Scalable3D {
    public mutating func scaleBy(x: Double = 1, y: Double = 1, z: Double = 1) {
        self = scaledBy(x: x, y: y, z: z)
    }

    public mutating func scale(by scale: Size3D) { self = scaled(by: scale) }
    public mutating func uniformlyScale(by scale: Double) { self = uniformlyScaled(by: scale) }
}

public protocol Rotatable3D {
    func rotated(by rotation: Rotation3D) -> Self
    mutating func rotate(by rotation: Rotation3D)
    func rotated(by quaternion: simd_quatd) -> Self
    mutating func rotate(by quaternion: simd_quatd)
}

extension Rotatable3D {
    public mutating func rotate(by rotation: Rotation3D) { self = rotated(by: rotation) }
    public mutating func rotate(by rotation: simd_quatd) { self = rotated(by: rotation) }
}

public protocol Shearable3D {
    func sheared(_ shear: AxisWithFactors) -> Self
    mutating func shear(_ shear: AxisWithFactors)
}

extension Shearable3D {
    public mutating func shear(_ shear: AxisWithFactors) { self = sheared(shear) }

    @usableFromInline
    internal func _shear(
        shearFunc: (Self, Axis3D, Double, Double) -> Self, shear: AxisWithFactors
    ) -> Self {
        switch shear {
        case .xAxis(let yShearFactor, let zShearFactor): return shearFunc(self, .x, yShearFactor, zShearFactor)
        case .yAxis(let xShearFactor, let zShearFactor): return shearFunc(self, .y, xShearFactor, zShearFactor)
        case .zAxis(let xShearFactor, let yShearFactor): return shearFunc(self, .z, xShearFactor, yShearFactor)
        }
    }
}

public protocol Volumetric {
    var size: Size3D { get }
    func contains(_ other: Self) -> Bool
    func contains(point: Point3D) -> Bool
    func union(_ other: Self) -> Self
    func intersection(_ other: Self) -> Self?
    mutating func formIntersection(_ other: Self)
    mutating func formUnion(_ other: Self)
    func containsAny(of points: [Point3D]) -> Bool
    func contains(anyOf points: [Point3D]) -> Bool
}

extension Volumetric {
    // Without any overlap there is nothing left to keep, so the value stays as it was.
    public mutating func formIntersection(_ other: Self) {
        if let shared = intersection(other) { self = shared }
    }

    public mutating func formUnion(_ other: Self) { self = union(other) }
}

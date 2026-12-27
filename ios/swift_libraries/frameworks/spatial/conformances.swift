// Which protocols each spatial type follows, with the types those protocols name
//
// Used by games that write code over several spatial types.
// Uses the protocols and the members declared beside each type.
//
// Main parts, in order: one block per type.

import Foundation
import simd
@_exported import Spatial

extension Vector3DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    AdditiveArithmetic,
    ProjectiveTransformable3DFloat
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension ProjectiveTransform3DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    Shearable3DProtocol,
    Transform3DProtocol
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Point3D:
    ProjectiveTransformable3D,
    Primitive3D,
    Rotatable3D,
    Translatable3D,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    ClampableWithinRectProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Vector3D:
    ProjectiveTransformable3D,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    Primitive3D,
    Rotatable3D,
    Scalable3D,
    Shearable3D
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Rect3D:
    ProjectiveTransformable3D,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    VolumetricProtocol,
    @unchecked Sendable,
    Primitive3D,
    Translatable3D,
    Scalable3D,
    Rotatable3D,
    Shearable3D,
    Volumetric,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Ray3D:
    ProjectiveTransformable3D,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol,
    Primitive3D,
    Translatable3D,
    Rotatable3D,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Rotation3D:
    ProjectiveTransformable3D,
    SpatialTypeProtocol,
    Rotatable3DProtocol,
    @unchecked Sendable,
    Rotatable3D,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Pose3D:
    ProjectiveTransformable3D,
    Translatable3D,
    Rotatable3D,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension Rotation3DFloat:
    ProjectiveTransformable3DFloat,
    SpatialTypeProtocol,
    Rotatable3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Pose3DFloat:
    ProjectiveTransformable3DFloat,
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Size3D:
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    VolumetricProtocol,
    Primitive3D,
    Scalable3D,
    Rotatable3D,
    Shearable3D,
    Volumetric
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension ScaledPose3D:
    Translatable3D,
    Rotatable3D,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension SphericalCoordinates3D:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{}

extension SphericalCoordinates3DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{}

extension Rect3DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    VolumetricProtocol,
    ProjectiveTransformable3DFloat
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension RotationAxis3DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{}

extension Angle2DFloat:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    Comparable,
    AdditiveArithmetic
{}

extension AffineTransform3DFloat:
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    Shearable3DProtocol,
    Transform3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Point3DFloat:
    SpatialTypeProtocol,
    Primitive3DProtocol,
    ClampableWithinRectProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol,
    ProjectiveTransformable3DFloat,
    @unchecked Sendable,
    Equatable,
    Codable,
    Hashable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Ray3DFloat:
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol,
    ProjectiveTransformable3DFloat,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension Size3DFloat:
    SpatialTypeProtocol,
    Primitive3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    VolumetricProtocol,
    AdditiveArithmetic,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension ScaledPose3DFloat:
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Rotatable3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{
    public typealias Scalar = Float
    public typealias AffineTransform = AffineTransform3DFloat
    public typealias ProjectiveTransform = ProjectiveTransform3DFloat
    public typealias Pose = Pose3DFloat
    public typealias Rect = Rect3DFloat
    public typealias Vector = Vector3DFloat
    public typealias Point = Point3DFloat
    public typealias Size = Size3DFloat
    public typealias Rotation = Rotation3DFloat
    public typealias Quaternion = simd_quatf
    public typealias AxisEnumeration = AxisWithFactorsFloat
}

extension AffineTransform3D:
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    Shearable3DProtocol,
    Transform3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    Shearable3D,
    Scalable3D,
    Rotatable3D,
    Translatable3D
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension ProjectiveTransform3D:
    SpatialTypeProtocol,
    Translatable3DProtocol,
    Scalable3DProtocol,
    Rotatable3DProtocol,
    Shearable3DProtocol,
    Transform3DProtocol,
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable,
    Shearable3D,
    Scalable3D,
    Rotatable3D,
    Translatable3D
{
    public typealias Scalar = Double
    public typealias AffineTransform = AffineTransform3D
    public typealias ProjectiveTransform = ProjectiveTransform3D
    public typealias Pose = Pose3D
    public typealias Rect = Rect3D
    public typealias Vector = Vector3D
    public typealias Point = Point3D
    public typealias Size = Size3D
    public typealias Rotation = Rotation3D
    public typealias Quaternion = simd_quatd
    public typealias AxisEnumeration = AxisWithFactors
}

extension RotationAxis3D:
    @unchecked Sendable,
    Equatable,
    Hashable,
    Codable,
    CustomStringConvertible,
    CustomReflectable
{}

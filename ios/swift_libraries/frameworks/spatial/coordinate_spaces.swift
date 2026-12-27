// Coordinate spaces arranged in a tree, and converting values from one to another.
//
// Used by games that keep positions in several frames of reference.
// Uses projective transforms.
//
// Main parts, in order: protocols, the world space, converting, spaces made from a transform, single precision.

import Foundation
import simd
@_exported import Spatial

public protocol ProjectiveTransformable3D {
    func applying(_ transform: ProjectiveTransform3D) -> Self
}

public protocol ProjectiveTransformable3DFloat: ProjectiveTransformable3D {
    func applying(_ transform: ProjectiveTransform3DFloat) -> Self
}

public protocol CoordinateSpace3D {
    associatedtype AncestorCoordinateSpace: CoordinateSpace3D
    var ancestorSpace: Self.AncestorCoordinateSpace? { get }
    func ancestorFromSpaceTransform() throws -> ProjectiveTransform3D
    func transform(from targetCoordinateSpace: Self) throws -> ProjectiveTransform3D
}

public protocol CoordinateSpace3DFloat: CoordinateSpace3D where AncestorCoordinateSpace: CoordinateSpace3DFloat {
    func ancestorFromSpaceTransformFloat() throws -> ProjectiveTransform3DFloat
}

public protocol CoordinateSpaceValue3D<Value> {
    associatedtype Value: ProjectiveTransformable3D
    func resolve<Space: CoordinateSpace3D>(in otherSpace: Space) throws -> Self.Value
}

extension Never: CoordinateSpace3D, CoordinateSpace3DFloat {
    public typealias AncestorCoordinateSpace = Never
    public var ancestorSpace: Never? { return nil }

    public func ancestorFromSpaceTransform() throws -> ProjectiveTransform3D {
        switch self {}
    }

    public func ancestorFromSpaceTransformFloat() throws -> ProjectiveTransform3DFloat {
        switch self {}
    }
}

public struct WorldReferenceCoordinateSpace: CoordinateSpace3D {
    public typealias AncestorCoordinateSpace = Never
    public var ancestorSpace: Never? { return nil }

    public func ancestorFromSpaceTransform() throws -> ProjectiveTransform3D {
        return ProjectiveTransform3D()
    }
}

extension WorldReferenceCoordinateSpace: CoordinateSpace3DFloat {
    public func ancestorFromSpaceTransformFloat() throws -> ProjectiveTransform3DFloat {
        return ProjectiveTransform3DFloat()
    }
}

extension CoordinateSpace3D where Self == WorldReferenceCoordinateSpace {
    public static var worldReference: WorldReferenceCoordinateSpace { return WorldReferenceCoordinateSpace() }
}

private enum CoordinateSpaceError: Error {
    case transformCannotBeUndone
}

// The transform from a space up to the root of its tree.
private func rootFromSpace<Space: CoordinateSpace3D>(_ space: Space) throws -> ProjectiveTransform3D {
    let near = try space.ancestorFromSpaceTransform()
    guard let parent = space.ancestorSpace else { return near }
    return try rootFromSpace(parent).concatenating(near)
}

extension CoordinateSpace3D {
    public func transform(from target: Self) throws -> ProjectiveTransform3D {
        guard let back = try rootFromSpace(self).inverse else { throw CoordinateSpaceError.transformCannotBeUndone }
        return back.concatenating(try rootFromSpace(target))
    }

    public func transform<Space: CoordinateSpace3D>(from target: Space) throws -> ProjectiveTransform3D {
        guard let back = try rootFromSpace(self).inverse else { throw CoordinateSpaceError.transformCannotBeUndone }
        return back.concatenating(try rootFromSpace(target))
    }

    public func convert<T: ProjectiveTransformable3D, Space: CoordinateSpace3D>(
        value: T, to targetCoordinateSpace: Space
    ) throws -> T {
        return value.applying(try targetCoordinateSpace.transform(from: self))
    }

    public func convert<T: ProjectiveTransformable3D, Space: CoordinateSpace3D>(
        value: T, from sourceCoordinateSpace: Space
    ) throws -> T {
        return value.applying(try transform(from: sourceCoordinateSpace))
    }

    public func convert<T: ProjectiveTransformable3D>(value: T, to targetCoordinateSpace: Self) throws -> T {
        return value.applying(try targetCoordinateSpace.transform(from: self))
    }

    public func convert<T: ProjectiveTransformable3D>(value: T, from targetCoordinateSpace: Self) throws -> T {
        return value.applying(try transform(from: targetCoordinateSpace))
    }
}

private struct MappedSpace<Base: CoordinateSpace3D>: CoordinateSpace3D {
    let base: Base
    let map: (Base) -> ProjectiveTransform3D
    var ancestorSpace: Base? { return base }

    func ancestorFromSpaceTransform() throws -> ProjectiveTransform3D {
        return map(base)
    }
}

extension CoordinateSpace3D {
    public func transformSpace(
        _ baseFromMapTransform: @escaping (Self) -> ProjectiveTransform3D
    ) -> some CoordinateSpace3D {
        return MappedSpace(base: self, map: baseFromMapTransform)
    }
}

private struct MappedSpaceFloat<Base: CoordinateSpace3DFloat>: CoordinateSpace3DFloat {
    let base: Base
    let map: (Base) -> ProjectiveTransform3DFloat
    var ancestorSpace: Base? { return base }

    func ancestorFromSpaceTransformFloat() throws -> ProjectiveTransform3DFloat {
        return map(base)
    }
}

extension ProjectiveTransformable3DFloat {
    public func applying(_ transform: ProjectiveTransform3D) -> Self {
        return applying(ProjectiveTransform3DFloat(transform))
    }
}

extension CoordinateSpace3DFloat {
    public func ancestorFromSpaceTransform() throws -> ProjectiveTransform3D {
        return ProjectiveTransform3D(try ancestorFromSpaceTransformFloat())
    }

    public func transformSpace(
        _ baseFromMapTransform: @escaping (Self) -> ProjectiveTransform3DFloat
    ) -> some CoordinateSpace3DFloat {
        return MappedSpaceFloat(base: self, map: baseFromMapTransform)
    }

    public func transform<Space: CoordinateSpace3DFloat>(from target: Space) throws -> ProjectiveTransform3DFloat {
        guard let back = try rootFromSpace(self).inverse else { throw CoordinateSpaceError.transformCannotBeUndone }
        return ProjectiveTransform3DFloat(back.concatenating(try rootFromSpace(target)))
    }

    public func convert<T: ProjectiveTransformable3DFloat, Space: CoordinateSpace3DFloat>(
        value: T, to targetCoordinateSpace: Space
    ) throws -> T {
        let change: ProjectiveTransform3DFloat = try targetCoordinateSpace.transform(from: self)
        return value.applying(change)
    }

    public func convert<T: ProjectiveTransformable3DFloat, Space: CoordinateSpace3DFloat>(
        value: T, from sourceCoordinateSpace: Space
    ) throws -> T {
        let change: ProjectiveTransform3DFloat = try transform(from: sourceCoordinateSpace)
        return value.applying(change)
    }
}

extension SIMD3: ProjectiveTransformable3D, ProjectiveTransformable3DFloat where Scalar == Float {
    public func applying(_ transform: ProjectiveTransform3DFloat) -> simd_float3 {
        return spatialProjected(transform.matrix, self)
    }
}

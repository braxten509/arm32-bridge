// Turns double precision Spatial values into single precision vectors.
//
// Used by games written in Swift.
// Uses the C value types of Spatial and Swift's vector and matrix types.
//
// Main parts, in order: three part vectors, the rotation number, the matrices.

import Foundation
import simd
@_exported import Spatial

extension SIMD3 where Scalar == Float {
    public init(rotationAxis: RotationAxis3D) {
        self.init(Float(rotationAxis.vector.x), Float(rotationAxis.vector.y), Float(rotationAxis.vector.z))
    }

    public init(_ rotationAxis: RotationAxis3D) { self.init(rotationAxis: rotationAxis) }
}

extension SIMD3 where Scalar == Float {
    public init(point: Point3D) {
        self.init(Float(point.vector.x), Float(point.vector.y), Float(point.vector.z))
    }

    public init(_ point: Point3D) { self.init(point: point) }
}

extension SIMD3 where Scalar == Float {
    public init(vector: Vector3D) {
        self.init(Float(vector.vector.x), Float(vector.vector.y), Float(vector.vector.z))
    }

    public init(_ vector: Vector3D) { self.init(vector: vector) }
}

extension SIMD3 where Scalar == Float {
    public init(size: Size3D) {
        self.init(Float(size.vector.x), Float(size.vector.y), Float(size.vector.z))
    }

    public init(_ size: Size3D) { self.init(size: size) }
}

extension simd_quatf {
    public init(rotation: Rotation3D) {
        let parts = rotation.quaternion.vector
        self.init(ix: Float(parts.x), iy: Float(parts.y), iz: Float(parts.z), r: Float(parts.w))
    }

    public init(_ rotation: Rotation3D) { self.init(rotation: rotation) }
}

extension simd_float4x3 {
    public init(affineTransform: AffineTransform3D) {
        let matrix = affineTransform.matrix
        self.init(columns: (
            SIMD3<Float>(narrowing: matrix.columns.0), SIMD3<Float>(narrowing: matrix.columns.1),
            SIMD3<Float>(narrowing: matrix.columns.2), SIMD3<Float>(narrowing: matrix.columns.3)
        ))
    }

    public init(_ affineTransform: AffineTransform3D) { self.init(affineTransform: affineTransform) }
}

extension simd_float4x4 {
    public init(projectiveTransform: ProjectiveTransform3D) {
        self.init(narrowing: projectiveTransform.matrix)
    }

    public init(affineTransform: AffineTransform3D) {
        let matrix = simd_float4x3(affineTransform: affineTransform)
        self.init(columns: (
            SIMD4<Float>(matrix.columns.0, 0), SIMD4<Float>(matrix.columns.1, 0),
            SIMD4<Float>(matrix.columns.2, 0), SIMD4<Float>(matrix.columns.3, 1)
        ))
    }

    public init(pose: Pose3D) {
        self.init(narrowing: pose.matrix)
    }

    public init(_ projectiveTransform: ProjectiveTransform3D) {
        self.init(projectiveTransform: projectiveTransform)
    }

    public init(_ affineTransform: AffineTransform3D) { self.init(affineTransform: affineTransform) }

    public init(_ pose: Pose3D) { self.init(pose: pose) }

    private init(narrowing matrix: simd_double4x4) {
        self.init(columns: (
            SIMD4<Float>(narrowing: matrix.columns.0), SIMD4<Float>(narrowing: matrix.columns.1),
            SIMD4<Float>(narrowing: matrix.columns.2), SIMD4<Float>(narrowing: matrix.columns.3)
        ))
    }
}

extension SIMD3 where Scalar == Float {
    fileprivate init(narrowing value: SIMD3<Double>) {
        self.init(Float(value.x), Float(value.y), Float(value.z))
    }
}

extension SIMD4 where Scalar == Float {
    fileprivate init(narrowing value: SIMD4<Double>) {
        self.init(Float(value.x), Float(value.y), Float(value.z), Float(value.w))
    }
}

// Turns single precision Spatial values into double precision vectors.
//
// Used by games written in Swift.
// Uses the C value types of Spatial and Swift's vector and matrix types.
//
// Main parts, in order: three part vectors, the rotation number, the matrices.

import Foundation
import simd
@_exported import Spatial

extension SIMD3 where Scalar == Double {
    public init(_ rotationAxis: RotationAxis3DFloat) {
        self.init(Double(rotationAxis.vector.x), Double(rotationAxis.vector.y), Double(rotationAxis.vector.z))
    }
}

extension SIMD3 where Scalar == Double {
    public init(_ point: Point3DFloat) {
        self.init(Double(point.vector.x), Double(point.vector.y), Double(point.vector.z))
    }
}

extension SIMD3 where Scalar == Double {
    public init(_ vector: Vector3DFloat) {
        self.init(Double(vector.vector.x), Double(vector.vector.y), Double(vector.vector.z))
    }
}

extension SIMD3 where Scalar == Double {
    public init(_ size: Size3DFloat) {
        self.init(Double(size.vector.x), Double(size.vector.y), Double(size.vector.z))
    }
}

extension simd_quatd {
    public init(_ rotation: Rotation3DFloat) {
        let parts = rotation.quaternion.vector
        self.init(ix: Double(parts.x), iy: Double(parts.y), iz: Double(parts.z), r: Double(parts.w))
    }
}

extension simd_double4x3 {
    public init(_ affineTransform: AffineTransform3DFloat) {
        let matrix = affineTransform.matrix
        self.init(columns: (
            SIMD3<Double>(widening: matrix.columns.0), SIMD3<Double>(widening: matrix.columns.1),
            SIMD3<Double>(widening: matrix.columns.2), SIMD3<Double>(widening: matrix.columns.3)
        ))
    }
}

extension simd_double4x4 {
    public init(_ projectiveTransform: ProjectiveTransform3DFloat) {
        self.init(widening: projectiveTransform.matrix)
    }

    public init(_ affineTransform: AffineTransform3DFloat) {
        let matrix = simd_double4x3(affineTransform)
        self.init(columns: (
            SIMD4<Double>(matrix.columns.0, 0), SIMD4<Double>(matrix.columns.1, 0),
            SIMD4<Double>(matrix.columns.2, 0), SIMD4<Double>(matrix.columns.3, 1)
        ))
    }

    public init(_ pose: Pose3DFloat) {
        self.init(widening: pose.matrix)
    }

    private init(widening matrix: simd_float4x4) {
        self.init(columns: (
            SIMD4<Double>(widening: matrix.columns.0), SIMD4<Double>(widening: matrix.columns.1),
            SIMD4<Double>(widening: matrix.columns.2), SIMD4<Double>(widening: matrix.columns.3)
        ))
    }
}

extension SIMD3 where Scalar == Double {
    fileprivate init(widening value: SIMD3<Float>) {
        self.init(Double(value.x), Double(value.y), Double(value.z))
    }
}

extension SIMD4 where Scalar == Double {
    fileprivate init(widening value: SIMD4<Float>) {
        self.init(Double(value.x), Double(value.y), Double(value.z), Double(value.w))
    }
}

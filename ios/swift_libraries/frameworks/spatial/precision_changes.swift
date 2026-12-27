// Changing vectors, matrices and shear factors between the two precisions
//
// Used by the spatial types.
// Uses Swift's vector and matrix types.
//
// Main parts, in order: widening, narrowing.

import Foundation
import simd
@_exported import Spatial

func spatialWidened(_ vector: simd_float3) -> simd_double3 {
    return simd_double3(Double(vector.x), Double(vector.y), Double(vector.z))
}

func spatialWidened(_ matrix: simd_float4x4) -> simd_double4x4 {
    return simd_double4x4(
        simd_double(matrix.columns.0), simd_double(matrix.columns.1), simd_double(matrix.columns.2),
        simd_double(matrix.columns.3))
}

func spatialNarrowed(_ matrix: simd_double4x4) -> simd_float4x4 {
    return simd_float4x4(
        simd_float(matrix.columns.0), simd_float(matrix.columns.1), simd_float(matrix.columns.2),
        simd_float(matrix.columns.3))
}

func spatialNarrowed(_ shear: AxisWithFactors) -> AxisWithFactorsFloat {
    switch shear {
    case .xAxis(let y, let z): return .xAxis(yShearFactor: Float(y), zShearFactor: Float(z))
    case .yAxis(let x, let z): return .yAxis(xShearFactor: Float(x), zShearFactor: Float(z))
    case .zAxis(let x, let y): return .zAxis(xShearFactor: Float(x), yShearFactor: Float(y))
    }
}

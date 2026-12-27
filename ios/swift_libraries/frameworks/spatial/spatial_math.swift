// Matrix and rotation math on double precision spatial values
//
// Used by the spatial types.
// Uses Swift's vector and matrix types.
//
// Main parts, in order: rotations, points, matrices, transforms, stored numbers.

import Foundation
import simd
@_exported import Spatial

// How far a number may be from its ideal value and still count as that value.
func spatialSlack(_ like: Double) -> Double {
    return Double.ulpOfOne.squareRoot() * 16
}

// A rotation that turns the forward axis, z, to the wanted direction and keeps y near up.
func spatialLook(forward: simd_double3, up: simd_double3) -> simd_quatd {
    let distance = simd_length(forward)
    if distance == 0 { return simd_quatd(ix: 0, iy: 0, iz: 0, r: 1) }
    let ahead = forward / distance
    var side = simd_cross(up, ahead)
    // Looking straight along up leaves the sideways direction open, so another one stands in.
    if simd_length(side) <= spatialSlack(distance) { side = simd_cross(simd_double3(0, 0, -1), ahead) }
    if simd_length(side) <= spatialSlack(distance) { side = simd_cross(simd_double3(1, 0, 0), ahead) }
    let across = simd_normalize(side)
    return simd_quatd(simd_double3x3(columns: (across, simd_cross(ahead, across), ahead)))
}

func spatialProjected(_ matrix: simd_double4x4, _ point: simd_double3) -> simd_double3 {
    let result = matrix * simd_double4(point.x, point.y, point.z, 1)
    return simd_double3(result.x, result.y, result.z) / result.w
}

func spatialDirection(_ matrix: simd_double4x4, _ vector: simd_double3) -> simd_double3 {
    let result = matrix * simd_double4(vector.x, vector.y, vector.z, 0)
    return simd_double3(result.x, result.y, result.z)
}

// Inclination is measured from the y axis, azimuth from z towards x.
func spatialCartesian(_ radius: Double, _ inclination: Double, _ azimuth: Double) -> simd_double3 {
    let flat = radius * Swift._sin(inclination)
    return simd_double3(flat * Swift._sin(azimuth), radius * Swift._cos(inclination),
        flat * Swift._cos(azimuth))
}

// The named axis stays; the other two move in proportion to it.
func spatialShear(_ shear: AxisWithFactors) -> simd_double3x3 {
    var columns = (simd_double3(1, 0, 0), simd_double3(0, 1, 0), simd_double3(0, 0, 1))
    switch shear {
    case .xAxis(let yShearFactor, let zShearFactor): columns.0 = simd_double3(1, yShearFactor, zShearFactor)
    case .yAxis(let xShearFactor, let zShearFactor): columns.1 = simd_double3(xShearFactor, 1, zShearFactor)
    case .zAxis(let xShearFactor, let yShearFactor): columns.2 = simd_double3(xShearFactor, yShearFactor, 1)
    }
    return simd_double3x3(columns: columns)
}

func spatialSquare(_ matrix: simd_double4x3) -> simd_double4x4 {
    return simd_double4x4(columns: (
        simd_double4(matrix.columns.0.x, matrix.columns.0.y, matrix.columns.0.z, 0),
        simd_double4(matrix.columns.1.x, matrix.columns.1.y, matrix.columns.1.z, 0),
        simd_double4(matrix.columns.2.x, matrix.columns.2.y, matrix.columns.2.z, 0),
        simd_double4(matrix.columns.3.x, matrix.columns.3.y, matrix.columns.3.z, 1)))
}

// Minus one on every named axis, one on the others.
func spatialSigns(_ axis: Axis3D, like: simd_double3) -> simd_double3 {
    return simd_double3(axis.contains(.x) ? -1 : 1, axis.contains(.y) ? -1 : 1, axis.contains(.z) ? -1 : 1)
}

// The rotation seen in a mirror that flips the axes with a sign of minus one.
func spatialMirrored(_ turn: simd_quatd, _ signs: simd_double3) -> simd_quatd {
    let handed = signs.x * signs.y * signs.z
    return simd_quatd(
        ix: turn.imag.x * signs.x * handed, iy: turn.imag.y * signs.y * handed, iz: turn.imag.z * signs.z * handed,
        r: turn.real)
}

func spatialPoseMatrix(_ position: simd_double3, _ turn: simd_quatd, scale: Double) -> simd_double4x4 {
    let part = simd_double3x3(turn)
    let first = part.columns.0 * scale
    let second = part.columns.1 * scale
    let third = part.columns.2 * scale
    return spatialSquare(simd_double4x3(first, second, third, position))
}

func spatialIsAffine(_ matrix: simd_double4x4) -> Bool {
    let slack = spatialSlack(matrix.columns.3.w)
    return Swift.abs(matrix.columns.0.w) <= slack && Swift.abs(matrix.columns.1.w) <= slack
        && Swift.abs(matrix.columns.2.w) <= slack && Swift.abs(matrix.columns.3.w - 1) <= slack
}

private func spatialLinear(_ matrix: simd_double4x4) -> [simd_double3] {
    return [matrix.columns.0, matrix.columns.1, matrix.columns.2].map { simd_double3($0.x, $0.y, $0.z) }
}

// The length of each column of the turning part; a mirrored transform counts its first as negative.
func spatialScale(_ matrix: simd_double4x4) -> simd_double3? {
    let columns = spatialLinear(matrix)
    var sizes = simd_double3(simd_length(columns[0]), simd_length(columns[1]), simd_length(columns[2]))
    if sizes.x == 0 || sizes.y == 0 || sizes.z == 0 { return nil }
    if simd_determinant(simd_double3x3(columns: (columns[0], columns[1], columns[2]))) < 0 { sizes.x = -sizes.x }
    return sizes
}

// The rotation left once the scale is taken out; nothing when the transform shears.
func spatialTurn(_ matrix: simd_double4x4) -> simd_quatd? {
    guard let sizes = spatialScale(matrix) else { return nil }
    let columns = spatialLinear(matrix)
    let first = columns[0] / sizes.x
    let second = columns[1] / sizes.y
    let third = columns[2] / sizes.z
    let slack = spatialSlack(sizes.x)
    if Swift.abs(simd_dot(first, second)) > slack || Swift.abs(simd_dot(first, third)) > slack { return nil }
    if Swift.abs(simd_dot(second, third)) > slack { return nil }
    return simd_quatd(simd_double3x3(columns: (first, second, third)))
}

// Position, rotation and scale of a transform that keeps shapes: one scale for all axes and no shear.
func spatialRigid(_ matrix: simd_double4x4)
    -> (position: simd_double3, rotation: simd_quatd, scale: Double)? {
    guard spatialIsAffine(matrix), let turn = spatialTurn(matrix), let sizes = spatialScale(matrix) else {
        return nil
    }
    let size = Swift.abs(sizes.x)
    let slack = spatialSlack(size) * Swift.max(1, size)
    if Swift.abs(sizes.y - size) > slack || Swift.abs(sizes.z - size) > slack || sizes.x < 0 { return nil }
    let last = matrix.columns.3
    return (simd_double3(last.x, last.y, last.z), turn, size)
}

func spatialUniform(_ matrix: simd_double4x4, _ dimensions: Dimension3DSet) -> Bool {
    let columns = spatialLinear(matrix)
    var sizes: [Double] = []
    for (number, column) in columns.enumerated() where dimensions.rawValue & (1 << number) != 0 {
        sizes.append(simd_length(column))
    }
    guard let first = sizes.first else { return true }
    return sizes.allSatisfy { Swift.abs($0 - first) <= spatialSlack(first) * Swift.max(1, first) }
}

func spatialBounds(_ points: [simd_double3]) -> (low: simd_double3, high: simd_double3) {
    var low = points.first ?? simd_double3()
    var high = low
    for point in points {
        low = simd_min(low, point)
        high = simd_max(high, point)
    }
    return (low, high)
}

func spatialNumbers(_ matrix: simd_double4x3) -> [Double] {
    let columns = [matrix.columns.0, matrix.columns.1, matrix.columns.2, matrix.columns.3]
    return columns.flatMap { [$0.x, $0.y, $0.z] }
}

func spatialNumbers(_ matrix: simd_double4x4) -> [Double] {
    let columns = [matrix.columns.0, matrix.columns.1, matrix.columns.2, matrix.columns.3]
    return columns.flatMap { [$0.x, $0.y, $0.z, $0.w] }
}

extension AffineTransform3D {
    // The twelve matrix numbers, column by column. The value is exactly its matrix.
    var numbers: [Double] { return spatialNumbers(matrix) }

    init(numbers: [Double]) {
        let columns = stride(from: 0, to: 12, by: 3).map { simd_double3(numbers[$0], numbers[$0 + 1], numbers[$0 + 2]) }
        self = unsafeBitCast(
            simd_double4x3(columns[0], columns[1], columns[2], columns[3]), to: AffineTransform3D.self)
    }

    init(lastRowDropped matrix: simd_double4x4) {
        let numbers = spatialNumbers(matrix)
        self.init(numbers: [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14].map { numbers[$0] })
    }
}

extension ProjectiveTransform3D {
    var numbers: [Double] { return spatialNumbers(matrix) }

    init(numbers: [Double]) {
        let columns = stride(from: 0, to: 16, by: 4).map {
            simd_double4(numbers[$0], numbers[$0 + 1], numbers[$0 + 2], numbers[$0 + 3])
        }
        self = unsafeBitCast(
            simd_double4x4(columns[0], columns[1], columns[2], columns[3]), to: ProjectiveTransform3D.self)
    }
}
